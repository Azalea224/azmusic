// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The YouTube Music provider.
//!
//! This talks to a service that has no public API for what a music player
//! needs, so everything here depends on behaviour YouTube can change without
//! notice. The crate is laid out to contain that:
//!
//! - Catalogue, search and library calls (arriving in milestones 1 and 3)
//!   go through the `ytmapi-rs` crate.
//! - Finding the audio stream is behind [`StreamResolver`], because it is the
//!   part that breaks most often. The resolver shipped today runs the
//!   external `yt-dlp` program ([`YtDlpResolver`]), which its own maintainers
//!   fix within days of a YouTube change and which users can update without
//!   waiting for an azmusic release.
//!
//! azmusic is not affiliated with or endorsed by YouTube or Google.

mod ytdlp;

use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{ProviderId, TrackId};
use azmusic_provider::{
    Capabilities, Playback, Provider, ProviderError, ResolveOptions, Result, StreamResolver,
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

/// The YouTube Music provider.
///
/// For now it can only make a known track playable. Search, browsing and the
/// library are added in milestones 1 and 3, and each appears in
/// [`Provider::capabilities`] as it lands.
pub struct YtMusicProvider {
    id: ProviderId,
    resolver: Arc<dyn StreamResolver>,
}

impl std::fmt::Debug for YtMusicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtMusicProvider")
            .field("resolver", &self.resolver.name())
            .finish()
    }
}

impl YtMusicProvider {
    /// A provider that finds streams with `resolver`.
    pub fn new(resolver: Arc<dyn StreamResolver>) -> Self {
        Self {
            id: ProviderId::new(PROVIDER_ID).expect("static id is valid"),
            resolver,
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

    #[tokio::test]
    async fn conforms_to_the_provider_rules() {
        let provider = YtMusicProvider::new(Arc::new(StubResolver));
        let known: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        check_conformance(&provider, &known).await;
    }

    #[tokio::test]
    async fn refuses_ids_that_are_not_video_ids() {
        let provider = YtMusicProvider::new(Arc::new(StubResolver));
        for raw in ["--exec=rm", "a b", "x", "../../etc/passwd"] {
            let id = TrackId::new(provider.id().clone(), raw).expect("non-empty");
            assert!(
                matches!(
                    provider.playback(&id).await,
                    Err(ProviderError::NotFound(_))
                ),
                "{raw} must be refused"
            );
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
