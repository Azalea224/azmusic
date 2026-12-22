// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Catalogue calls to YouTube Music, through the `ytmapi-rs` crate.
//!
//! The network calls live in [`Catalog`]. Turning `ytmapi-rs` values into
//! azmusic's own types is done by the plain functions below it, which are
//! what the tests cover: nothing in this module can be tested against the
//! real service from CI.

use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    AlbumId, AlbumRef, ArtistRef, Artwork, LikeStatus, ProviderId, Thumbnail, Track, TrackId,
};
use azmusic_provider::{ProviderError, Result};
use tokio::sync::OnceCell;
use ytmapi_rs::auth::noauth::NoAuthToken;
use ytmapi_rs::common::{Explicit, YoutubeID};
use ytmapi_rs::error::ErrorKind;
use ytmapi_rs::parse::SearchResultSong;

use crate::is_video_id;

/// Where catalogue answers come from. The provider holds one of these so
/// its tests can supply answers without the network.
#[async_trait]
pub(crate) trait CatalogSource: Send + Sync + std::fmt::Debug {
    /// Searches for songs.
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>>;
}

/// The signed-out connection to YouTube Music.
///
/// The connection needs one request to set itself up, so it is made on first
/// use and then kept. A failed attempt is not kept, so the next call tries
/// again.
#[derive(Default)]
pub(crate) struct Catalog {
    client: OnceCell<ytmapi_rs::YtMusic<NoAuthToken>>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("connected", &self.client.initialized())
            .finish()
    }
}

impl Catalog {
    async fn client(&self) -> Result<&ytmapi_rs::YtMusic<NoAuthToken>> {
        self.client
            .get_or_try_init(|| async {
                ytmapi_rs::YtMusic::new_unauthenticated()
                    .await
                    .map_err(provider_error)
            })
            .await
    }
}

#[async_trait]
impl CatalogSource for Catalog {
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>> {
        let songs = self
            .client()
            .await?
            .search_songs(text)
            .await
            .map_err(provider_error)?;
        Ok(songs
            .into_iter()
            .filter_map(|song| track_from_song(provider, song))
            .collect())
    }
}

/// A search result as a track. `None` if the id is not one azmusic would be
/// willing to hand to the stream resolver.
pub(crate) fn track_from_song(provider: &ProviderId, song: SearchResultSong) -> Option<Track> {
    let raw_id = song.video_id.get_raw();
    if !is_video_id(raw_id) {
        return None;
    }
    let id = TrackId::new(provider.clone(), raw_id).ok()?;
    let album = song.album.map(|album| AlbumRef {
        id: AlbumId::new(provider.clone(), album.id.get_raw()).ok(),
        title: album.name,
    });
    let artwork = Artwork(
        song.thumbnails
            .into_iter()
            .map(|thumbnail| Thumbnail {
                url: thumbnail.url,
                width: u32::try_from(thumbnail.width).ok(),
                height: u32::try_from(thumbnail.height).ok(),
            })
            .collect(),
    );
    Some(Track {
        id,
        title: song.title,
        // Search gives the artists as one line of text, without ids.
        artists: vec![ArtistRef {
            id: None,
            name: song.artist,
        }],
        album,
        duration: parse_clock(&song.duration),
        artwork,
        explicit: matches!(song.explicit, Explicit::IsExplicit),
        like: LikeStatus::Indifferent,
    })
}

/// Reads a length written as a clock: `3:07`, `1:02:03`, or `45`.
pub(crate) fn parse_clock(text: &str) -> Option<Duration> {
    let mut seconds: u64 = 0;
    let mut parts = 0;
    for part in text.trim().split(':') {
        let value: u64 = part.parse().ok()?;
        // Minutes and seconds only go up to 59 once there is a part before
        // them.
        if parts > 0 && value > 59 {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(value)?;
        parts += 1;
    }
    (1..=3)
        .contains(&parts)
        .then(|| Duration::from_secs(seconds))
}

/// Sorts a `ytmapi-rs` error into the kinds the interface reacts to.
pub(crate) fn provider_error(error: ytmapi_rs::Error) -> ProviderError {
    let message = error.to_string();
    // The full text can be long and technical. It goes to the log; the
    // interface gets something a person can act on.
    tracing::debug!(error = %message, "YouTube Music request failed");
    match error.into_kind() {
        ErrorKind::Web { .. } | ErrorKind::Io(_) => {
            ProviderError::Network("YouTube Music could not be reached".into())
        }
        ErrorKind::OAuthTokenExpired { .. } => ProviderError::AuthExpired,
        ErrorKind::OtherErrorCodeInResponse { code: 429, .. } => ProviderError::RateLimited,
        ErrorKind::OtherErrorCodeInResponse { code: 401, .. } => ProviderError::AuthRequired,
        // The response was not shaped the way the parser expects, which is
        // what a change on YouTube's side looks like.
        ErrorKind::JsonParsing(_)
        | ErrorKind::InvalidResponse { .. }
        | ErrorKind::UnableToParseYtCfg { .. }
        | ErrorKind::NoVisitorData
        | ErrorKind::ApiStatusFailed => ProviderError::Incompatible(first_line(&message)),
        _ => ProviderError::Other(first_line(&message)),
    }
}

/// `ytmapi-rs` errors can carry the whole response. Keep what fits on a
/// line of the interface.
fn first_line(message: &str) -> String {
    const LIMIT: usize = 200;
    let line = message.lines().next().unwrap_or_default();
    match line.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use ytmapi_rs::query::SearchQuery;
    use ytmapi_rs::query::search::{FilteredSearch, SongsFilter};

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new(crate::PROVIDER_ID).unwrap()
    }

    /// `SearchResultSong` cannot be built directly from outside its crate,
    /// so tests make one the way the crate itself would read it back.
    fn song(value: serde_json::Value) -> SearchResultSong {
        serde_json::from_value(value).unwrap()
    }

    /// The query `Catalog::search_songs` sends, for parsing canned replies.
    fn songs_query() -> SearchQuery<'static, FilteredSearch<SongsFilter>> {
        "x".into()
    }

    fn full_song() -> serde_json::Value {
        json!({
            "title": "Paper Lanterns",
            "artist": "Nadia Rowe & Koji Arai",
            "album": { "name": "Low Tide", "id": "MPREb_abcdefghijk" },
            "duration": "3:34",
            "plays": "1.2M plays",
            "explicit": "IsExplicit",
            "video_id": "dQw4w9WgXcQ",
            "thumbnails": [
                { "height": 60, "width": 60, "url": "https://img.example/60.jpg" },
                { "height": 120, "width": 120, "url": "https://img.example/120.jpg" }
            ]
        })
    }

    #[test]
    fn maps_every_field_of_a_song() {
        let track = track_from_song(&provider(), song(full_song())).unwrap();
        assert_eq!(track.id.to_string(), "ytmusic:dQw4w9WgXcQ");
        assert_eq!(track.title, "Paper Lanterns");
        assert_eq!(track.artist_line(), "Nadia Rowe & Koji Arai");
        let album = track.album.unwrap();
        assert_eq!(album.title, "Low Tide");
        assert_eq!(album.id.unwrap().to_string(), "ytmusic:MPREb_abcdefghijk");
        assert_eq!(track.duration, Some(Duration::from_secs(214)));
        assert!(track.explicit);
        assert_eq!(track.artwork.0.len(), 2);
        assert_eq!(track.artwork.0[1].url, "https://img.example/120.jpg");
        assert_eq!(track.artwork.0[1].width, Some(120));
    }

    #[test]
    fn a_song_without_an_album_or_a_readable_length_still_maps() {
        let mut value = full_song();
        value["album"] = serde_json::Value::Null;
        value["duration"] = json!("");
        value["explicit"] = json!("NotExplicit");
        let track = track_from_song(&provider(), song(value)).unwrap();
        assert!(track.album.is_none());
        assert_eq!(track.duration, None);
        assert!(!track.explicit);
    }

    #[test]
    fn drops_songs_whose_id_is_not_a_video_id() {
        for bad in ["", "--exec=rm -rf", "a b c d e f"] {
            let mut value = full_song();
            value["video_id"] = json!(bad);
            assert!(
                track_from_song(&provider(), song(value)).is_none(),
                "{bad:?} was accepted"
            );
        }
    }

    #[test]
    fn reads_clock_lengths() {
        assert_eq!(parse_clock("3:07"), Some(Duration::from_secs(187)));
        assert_eq!(parse_clock("0:45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_clock("1:02:03"), Some(Duration::from_secs(3723)));
        assert_eq!(parse_clock("45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_clock(" 10:00 "), Some(Duration::from_secs(600)));
    }

    #[test]
    fn rejects_text_that_is_not_a_clock() {
        for bad in ["", "abc", "3:", ":07", "3:75", "1:2:3:4", "-1:00", "3.5"] {
            assert_eq!(parse_clock(bad), None, "{bad:?} was accepted");
        }
    }

    #[test]
    fn sorts_errors_by_what_the_user_can_do() {
        // A reply that is not JSON at all is what a changed service or a
        // captive portal looks like.
        let query = songs_query();
        let error = ytmapi_rs::process_json::<_, NoAuthToken>("<html>".to_owned(), query)
            .expect_err("not JSON");
        assert!(matches!(
            provider_error(error),
            ProviderError::Incompatible(_)
        ));

        // An error object in the reply.
        let query = songs_query();
        let reply = json!({ "error": { "code": 429, "message": "slow down" } }).to_string();
        let error =
            ytmapi_rs::process_json::<_, NoAuthToken>(reply, query).expect_err("an error reply");
        assert!(matches!(provider_error(error), ProviderError::RateLimited));
    }

    #[test]
    fn an_empty_reply_is_an_incompatibility_not_a_crash() {
        let query = songs_query();
        let result = ytmapi_rs::process_json::<_, NoAuthToken>("{}".to_owned(), query);
        match result {
            // Either reading is acceptable; what matters is that it maps.
            Ok(songs) => assert!(songs.is_empty()),
            Err(error) => assert!(matches!(
                provider_error(error),
                ProviderError::Incompatible(_)
            )),
        }
    }

    #[test]
    fn long_messages_are_cut_to_one_line() {
        let long = format!("{}\nsecond line", "x".repeat(500));
        let cut = first_line(&long);
        assert!(cut.ends_with("..."));
        assert_eq!(cut.chars().count(), 203);
        assert_eq!(first_line("short"), "short");
    }
}
