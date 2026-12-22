// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The YouTube Music provider.
//!
//! This talks to a service that has no public API for what a music player
//! needs, so everything here depends on behaviour YouTube can change without
//! notice. The crate is laid out to contain that:
//!
//! - Catalogue, search and library calls go through the `ytmapi-rs` crate,
//!   in the `catalog` module. Song search, the radio that follows a track
//!   and looking one track up are there now; the rest arrives in
//!   milestone 3.
//! - Finding the audio stream is behind [`StreamResolver`], because it is the
//!   part that breaks most often. The resolver shipped today runs the
//!   external `yt-dlp` program ([`YtDlpResolver`]), which its own maintainers
//!   fix within days of a YouTube change and which users can update without
//!   waiting for an azmusic release.
//!
//! azmusic is not affiliated with or endorsed by YouTube or Google.

mod catalog;
mod ytdlp;

use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{
    AlbumId, ArtistId, Item, PlaylistId, ProviderId, SearchFilter, SearchQuery, SearchResults,
    Shelf, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LinkTarget, Playback, Provider, ProviderError, ResolveOptions,
    Result, StreamResolver,
};

pub use ytdlp::YtDlpResolver;

/// The provider id that prefixes every YouTube Music item id.
pub const PROVIDER_ID: &str = "ytmusic";

/// The web address of a track, for sharing and for the stream resolver.
pub fn watch_url(track: &TrackId) -> String {
    format!("https://music.youtube.com/watch?v={}", track.raw())
}

/// Whether `raw` looks like a YouTube video id. Checked before an id is put
/// on a command line or into a URL.
pub fn is_video_id(raw: &str) -> bool {
    (6..=20).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The host of the service's web addresses.
const WEB_HOST: &str = "music.youtube.com";

/// Whether `raw` could be the id of an album, artist or playlist: the same
/// characters as a video id, and no longer than the service makes them.
fn is_page_id(raw: &str) -> bool {
    (2..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What a `https://music.youtube.com/...` address points at.
///
/// A track's address can also name the playlist it was playing from
/// (`watch?v=...&list=...`); the track is what the link is to.
fn link_target(provider: &ProviderId, url: &str) -> Option<LinkTarget> {
    let url = url::Url::parse(url).ok()?;
    if url.scheme() != "https" || url.host_str() != Some(WEB_HOST) {
        return None;
    }
    let parameter = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let mut path = url.path_segments()?;
    match (path.next()?, path.next()) {
        ("watch", None) => {
            let raw = parameter("v").filter(|raw| is_video_id(raw))?;
            TrackId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Track)
        }
        ("playlist", None) => {
            let raw = parameter("list").filter(|raw| is_page_id(raw))?;
            PlaylistId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Playlist)
        }
        ("channel", Some(raw)) if is_page_id(raw) => ArtistId::new(provider.clone(), raw)
            .ok()
            .map(LinkTarget::Artist),
        // Albums are browse pages whose ids start this way.
        ("browse", Some(raw)) if raw.starts_with("MPREb_") && is_page_id(raw) => {
            AlbumId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Album)
        }
        _ => None,
    }
}

/// The YouTube Music provider.
///
/// For now it can search for songs, look one track up, find the radio that
/// follows a track and make a track playable, all signed out. Browsing, the
/// library and signing in are added in milestone 3, and each appears in
/// [`Provider::capabilities`] as it lands.
pub struct YtMusicProvider {
    id: ProviderId,
    resolver: Arc<dyn StreamResolver>,
    catalog: Arc<dyn catalog::CatalogSource>,
}

impl std::fmt::Debug for YtMusicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtMusicProvider")
            .field("resolver", &self.resolver.name())
            .finish()
    }
}

impl YtMusicProvider {
    /// The queue the service plays from `track`, the track itself first.
    async fn watch_queue(&self, track: &TrackId) -> Result<Vec<Track>> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        self.catalog.watch_queue(&self.id, track.raw()).await
    }

    /// A provider that finds streams with `resolver`.
    pub fn new(resolver: Arc<dyn StreamResolver>) -> Self {
        Self::with_catalog(resolver, Arc::new(catalog::Catalog::default()))
    }

    fn with_catalog(
        resolver: Arc<dyn StreamResolver>,
        catalog: Arc<dyn catalog::CatalogSource>,
    ) -> Self {
        Self {
            id: ProviderId::new(PROVIDER_ID).expect("static id is valid"),
            resolver,
            catalog,
        }
    }
}

#[async_trait]
impl Provider for YtMusicProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "YouTube Music"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Search)
            .with(Capability::TrackInfo)
            .with(Capability::Radio)
    }

    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        link_target(&self.id, url)
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        // Only songs for now; albums, artists and playlists need pages to
        // open them on, which arrive in milestone 3.
        if !matches!(query.filter, None | Some(SearchFilter::Tracks)) {
            return Err(ProviderError::Unsupported(Capability::Search));
        }
        let text = query.text.trim();
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        let tracks = self.catalog.search_songs(&self.id, text).await?;
        Ok(SearchResults {
            top: None,
            shelves: vec![Shelf {
                title: "Songs".into(),
                items: tracks.into_iter().map(Item::Track).collect(),
            }],
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        // The queue that follows a track starts with the track itself.
        self.watch_queue(id)
            .await?
            .into_iter()
            .find(|track| &track.id == id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        let mut seen = std::collections::HashSet::from([seed.clone()]);
        Ok(self
            .watch_queue(seed)
            .await?
            .into_iter()
            // The seed comes first in the reply, and a track can turn up
            // twice in a long queue.
            .filter(|track| seen.insert(track.id.clone()))
            .collect())
    }

    async fn playback(&self, track: &TrackId) -> Result<Playback> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        let stream = self
            .resolver
            .resolve(track, &ResolveOptions::default())
            .await?;
        Ok(Playback::Stream(stream))
    }
}

#[cfg(test)]
mod tests {
    use azmusic_provider::StreamDescriptor;
    use azmusic_provider::testkit::check_conformance;

    use super::*;

    /// A resolver that answers without running anything.
    struct StubResolver;

    #[async_trait]
    impl StreamResolver for StubResolver {
        fn name(&self) -> &str {
            "stub"
        }

        async fn resolve(&self, track: &TrackId, _: &ResolveOptions) -> Result<StreamDescriptor> {
            Ok(StreamDescriptor::from_url(format!(
                "https://stream.example/{}",
                track.raw()
            )))
        }
    }

    /// A catalogue that answers from memory.
    #[derive(Debug)]
    struct StubCatalog;

    #[async_trait]
    impl catalog::CatalogSource for StubCatalog {
        async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>> {
            let known = [
                ("dQw4w9WgXcQ", "Paper Lanterns"),
                ("abcdefghijk", "Low Tide"),
            ];
            Ok(known
                .into_iter()
                .filter(|(_, title)| title.to_lowercase().contains(&text.to_lowercase()))
                .map(|(raw, title)| stub_track(provider, raw, title))
                .collect())
        }

        /// The track asked about, two that follow it, and the first of
        /// those again, as a long queue from the service can repeat itself.
        async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>> {
            if video_id == "unknownVideo" {
                return Ok(vec![stub_track(provider, "abcdefghijk", "Low Tide")]);
            }
            Ok(vec![
                stub_track(provider, video_id, "The seed"),
                stub_track(provider, "abcdefghijk", "Low Tide"),
                stub_track(provider, "zyxwvutsrqp", "High Tide"),
                stub_track(provider, "abcdefghijk", "Low Tide"),
            ])
        }
    }

    fn stub_track(provider: &ProviderId, raw: &str, title: &str) -> Track {
        Track {
            id: TrackId::new(provider.clone(), raw).unwrap(),
            title: title.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: azmusic_model::Artwork::default(),
            explicit: false,
            like: azmusic_model::LikeStatus::Indifferent,
        }
    }

    fn offline_provider() -> YtMusicProvider {
        YtMusicProvider::with_catalog(Arc::new(StubResolver), Arc::new(StubCatalog))
    }

    #[tokio::test]
    async fn conforms_to_the_provider_rules() {
        let provider = offline_provider();
        let known: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        check_conformance(&provider, &known).await;
    }

    #[tokio::test]
    async fn search_returns_one_shelf_of_songs() {
        let provider = offline_provider();
        let results = provider
            .search(&SearchQuery::new(" lantern "))
            .await
            .unwrap();
        let titles: Vec<_> = results.tracks().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Paper Lanterns"]);
        assert_eq!(results.shelves.len(), 1);
    }

    #[tokio::test]
    async fn an_empty_search_asks_nothing_and_finds_nothing() {
        let provider = offline_provider();
        let results = provider.search(&SearchQuery::new("   ")).await.unwrap();
        assert_eq!(results.tracks().count(), 0);
    }

    #[tokio::test]
    async fn searching_for_other_kinds_is_not_supported_yet() {
        let provider = offline_provider();
        let query = SearchQuery {
            text: "lantern".into(),
            filter: Some(SearchFilter::Albums),
        };
        assert!(matches!(
            provider.search(&query).await,
            Err(ProviderError::Unsupported(Capability::Search))
        ));
    }

    #[tokio::test]
    async fn radio_follows_the_seed_without_repeating_anything() {
        let provider = offline_provider();
        let seed: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        let titles: Vec<_> = provider
            .radio(&seed)
            .await
            .unwrap()
            .into_iter()
            .map(|track| track.title)
            .collect();
        assert_eq!(titles, ["Low Tide", "High Tide"]);
    }

    #[tokio::test]
    async fn looks_one_track_up() {
        let provider = offline_provider();
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        assert_eq!(provider.track(&id).await.unwrap().title, "The seed");

        // The service answered, but not about this track.
        let unknown: TrackId = "ytmusic:unknownVideo".parse().expect("valid id");
        assert!(matches!(
            provider.track(&unknown).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn refuses_ids_that_are_not_video_ids() {
        let provider = offline_provider();
        for raw in ["--exec=rm", "a b", "x", "../../etc/passwd"] {
            let id = TrackId::new(provider.id().clone(), raw).expect("non-empty");
            assert!(
                matches!(
                    provider.playback(&id).await,
                    Err(ProviderError::NotFound(_))
                ),
                "{raw} must be refused"
            );
            assert!(
                matches!(provider.radio(&id).await, Err(ProviderError::NotFound(_))),
                "{raw} must be refused as a radio seed"
            );
            assert!(
                matches!(provider.track(&id).await, Err(ProviderError::NotFound(_))),
                "{raw} must be refused as a track to look up"
            );
        }
    }

    #[test]
    fn works_out_what_a_web_address_points_at() {
        let provider = offline_provider();
        let target = |url: &str| provider.link_target(url);
        let shown = |target: Option<LinkTarget>| match target {
            Some(LinkTarget::Track(id)) => format!("track {id}"),
            Some(LinkTarget::Album(id)) => format!("album {id}"),
            Some(LinkTarget::Artist(id)) => format!("artist {id}"),
            Some(LinkTarget::Playlist(id)) => format!("playlist {id}"),
            None => "nothing".to_owned(),
        };
        for (url, expected) in [
            (
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
                "track ytmusic:dQw4w9WgXcQ",
            ),
            // A track that was playing from a playlist is still a track.
            (
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ",
                "track ytmusic:dQw4w9WgXcQ",
            ),
            (
                "https://music.youtube.com/playlist?list=PL0123456789abcdef",
                "playlist ytmusic:PL0123456789abcdef",
            ),
            (
                "https://music.youtube.com/channel/UC4JNeITH4P7G51C1hJoG6vQ",
                "artist ytmusic:UC4JNeITH4P7G51C1hJoG6vQ",
            ),
            (
                "https://music.youtube.com/browse/MPREb_bSAQXEE4uF4",
                "album ytmusic:MPREb_bSAQXEE4uF4",
            ),
            ("https://music.youtube.com/watch?v=--exec=rm", "nothing"),
            ("https://music.youtube.com/watch", "nothing"),
            ("https://music.youtube.com/explore", "nothing"),
            ("https://music.youtube.com/browse/FEmusic_home", "nothing"),
            ("http://music.youtube.com/watch?v=dQw4w9WgXcQ", "nothing"),
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "nothing"),
            (
                "https://music.youtube.com.example.net/watch?v=dQw4w9WgXcQ",
                "nothing",
            ),
            ("not an address", "nothing"),
        ] {
            assert_eq!(shown(target(url)), expected, "{url}");
        }
    }

    #[test]
    fn builds_the_watch_url() {
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        assert_eq!(
            watch_url(&id),
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }
}
