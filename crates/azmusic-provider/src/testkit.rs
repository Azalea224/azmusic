// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A fake provider and the conformance suite.
//!
//! [`FakeProvider`] serves a small in-memory catalogue so the core and the UI
//! can be developed and tested with no network. [`check_conformance`] is the
//! set of rules every provider must follow; each provider crate runs it
//! against itself in its tests.

use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    ArtistRef, Artwork, Item, LikeStatus, ProviderId, SearchQuery, SearchResults, Shelf, Track,
    TrackId,
};

use crate::{
    Capabilities, Capability, LinkTarget, Playback, Provider, ProviderError, Result,
    StreamDescriptor,
};

/// An in-memory provider with a handful of made-up tracks.
#[derive(Debug, Clone)]
pub struct FakeProvider {
    id: ProviderId,
    tracks: Vec<Track>,
    /// When set, every track plays this instead of a `fake://` address.
    stream_url: Option<String>,
}

impl FakeProvider {
    /// A provider with the id `fake` and a fixed demo catalogue.
    pub fn new() -> Self {
        let id = ProviderId::new("fake").expect("static id is valid");
        let tracks = [
            ("t1", "Morning Static", "The Placeholders", 187),
            ("t2", "Paper Lanterns", "Nadia Rowe", 214),
            ("t3", "Low Tide Radio", "The Placeholders", 242),
            ("t4", "Static in the Afternoon", "Koji Arai", 199),
            ("t5", "Lantern Song", "Nadia Rowe", 176),
        ]
        .into_iter()
        .map(|(raw, title, artist, secs)| Track {
            id: TrackId::new(id.clone(), raw).expect("static id is valid"),
            title: title.to_owned(),
            artists: vec![ArtistRef {
                id: None,
                name: artist.to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(secs)),
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        })
        .collect();
        Self {
            id,
            tracks,
            stream_url: None,
        }
    }

    /// Makes every track play `url`, so a real audio engine has something
    /// to play. Without this, tracks resolve to `fake://` addresses that
    /// only a test engine accepts.
    #[must_use]
    pub fn with_stream_url(mut self, url: impl Into<String>) -> Self {
        self.stream_url = Some(url.into());
        self
    }

    /// Adds `count` generated tracks to the catalogue, all matching the
    /// search "track". For trying the interface with a long list.
    #[must_use]
    pub fn with_generated(mut self, count: usize) -> Self {
        const ARTISTS: [&str; 4] = [
            "The Placeholders",
            "Nadia Rowe",
            "Koji Arai",
            "Vale & Finch",
        ];
        let id = self.id.clone();
        self.tracks.extend((1..=count).map(|n| Track {
            id: TrackId::new(id.clone(), format!("g{n}")).expect("generated id is valid"),
            title: format!("Generated Track {n}"),
            artists: vec![ArtistRef {
                id: None,
                name: ARTISTS[n % ARTISTS.len()].to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(120 + (n as u64 * 37) % 240)),
            artwork: Artwork::default(),
            explicit: n % 9 == 0,
            like: LikeStatus::Indifferent,
        }));
        self
    }

    /// The whole catalogue.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }
}

impl Default for FakeProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for FakeProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Fake Music"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Radio)
    }

    /// `https://fake.example/track/<id>` points at a track.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let raw = url.strip_prefix("https://fake.example/track/")?;
        TrackId::new(self.id.clone(), raw)
            .ok()
            .map(LinkTarget::Track)
    }

    async fn playback(&self, track: &TrackId) -> Result<Playback> {
        self.track(track).await?;
        let url = match &self.stream_url {
            Some(url) => url.clone(),
            None => format!("fake://{}", track.raw()),
        };
        Ok(Playback::Stream(StreamDescriptor::from_url(url)))
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let needle = query.text.to_lowercase();
        let items: Vec<Item> = self
            .tracks
            .iter()
            .filter(|t| {
                t.title.to_lowercase().contains(&needle)
                    || t.artist_line().to_lowercase().contains(&needle)
            })
            .cloned()
            .map(Item::Track)
            .collect();
        Ok(SearchResults {
            top: None,
            shelves: vec![Shelf {
                title: "Songs".into(),
                items,
            }],
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        self.tracks
            .iter()
            .find(|t| &t.id == id)
            .cloned()
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        self.track(seed).await?;
        Ok(self
            .tracks
            .iter()
            .filter(|t| &t.id != seed)
            .cloned()
            .collect())
    }
}

/// Checks the rules every provider must follow, panicking with a description
/// of the first one broken.
///
/// `known_track` must be a track the provider can serve without signing in.
///
/// The rules:
/// 1. Every id the provider returns is namespaced with its own provider id.
/// 2. A capability that is not advertised returns `Unsupported` for that
///    capability, rather than some other error or a silent empty result.
/// 3. Asking to play a track from a different provider is `NotFound`.
/// 4. Radio does not hand back the track it was seeded with, and looking a
///    track up returns that track.
pub async fn check_conformance(provider: &dyn Provider, known_track: &TrackId) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    assert_eq!(
        known_track.provider(),
        &id,
        "known_track must belong to the provider under test"
    );

    if caps.has(Capability::Search) {
        let results = provider
            .search(&SearchQuery::new("a"))
            .await
            .expect("search is advertised, so it must work");
        for track in results.tracks() {
            assert_eq!(
                track.id.provider(),
                &id,
                "search returned a foreign id: {}",
                track.id
            );
        }
    } else {
        assert_unsupported(
            provider.search(&SearchQuery::new("a")).await,
            Capability::Search,
        );
    }

    if caps.has(Capability::Radio) {
        let tracks = provider
            .radio(known_track)
            .await
            .expect("radio is advertised");
        for track in &tracks {
            assert_eq!(
                track.id.provider(),
                &id,
                "radio returned a foreign id: {}",
                track.id
            );
            assert_ne!(&track.id, known_track, "radio returned its own seed");
        }
    } else {
        assert_unsupported(provider.radio(known_track).await, Capability::Radio);
    }

    if caps.has(Capability::TrackInfo) {
        let track = provider
            .track(known_track)
            .await
            .expect("track lookup is advertised");
        assert_eq!(
            &track.id, known_track,
            "looking a track up returned a different one"
        );
    } else {
        assert_unsupported(provider.track(known_track).await, Capability::TrackInfo);
    }

    if !caps.has(Capability::Home) {
        assert_unsupported(provider.home().await, Capability::Home);
    }
    if !caps.has(Capability::Lyrics) {
        assert_unsupported(provider.lyrics(known_track).await, Capability::Lyrics);
    }
    if !caps.has(Capability::Rating) {
        assert_unsupported(
            provider.rate(known_track, LikeStatus::Liked).await,
            Capability::Rating,
        );
    }
    if !caps.has(Capability::Auth) {
        assert_unsupported(provider.sign_out().await, Capability::Auth);
    }

    provider
        .playback(known_track)
        .await
        .expect("a known track must be playable");

    let foreign = TrackId::new(
        ProviderId::new("someone-else").expect("static id is valid"),
        known_track.raw(),
    )
    .expect("static id is valid");
    match provider.playback(&foreign).await {
        Err(ProviderError::NotFound(_)) => {}
        other => panic!("playing a foreign track must be NotFound, got {other:?}"),
    }
}

fn assert_unsupported<T: std::fmt::Debug>(result: Result<T>, capability: Capability) {
    match result {
        Err(ProviderError::Unsupported(got)) if got == capability => {}
        other => panic!("expected Unsupported({capability:?}), got {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_provider_conforms() {
        let provider = FakeProvider::new();
        let known = provider.tracks()[0].id.clone();
        check_conformance(&provider, &known).await;
    }

    #[tokio::test]
    async fn search_matches_title_and_artist() {
        let provider = FakeProvider::new();
        let by_title = provider
            .search(&SearchQuery::new("lantern"))
            .await
            .expect("search");
        assert_eq!(by_title.tracks().count(), 2);
        let by_artist = provider
            .search(&SearchQuery::new("placeholders"))
            .await
            .expect("search");
        assert_eq!(by_artist.tracks().count(), 2);
    }
}
