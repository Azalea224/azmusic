// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How a provider hands a track over for playback.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::Result;

/// An audio stream the audio engine can open by itself.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamDescriptor {
    /// Where the audio is. Usually HTTPS; `file://` for local music.
    pub url: String,
    /// Extra HTTP headers the server requires.
    pub headers: BTreeMap<String, String>,
    /// Codec name as the service reports it, such as `opus` or `mp4a.40.2`.
    pub codec: Option<String>,
    /// Average bitrate in kbit/s.
    pub bitrate_kbps: Option<u32>,
    /// Track length, when the service reports it with the stream.
    pub duration: Option<Duration>,
    /// When the URL stops working. Streaming services sign URLs for a few
    /// hours; the core re-resolves instead of playing an expired one.
    pub expires_at: Option<SystemTime>,
}

impl fmt::Debug for StreamDescriptor {
    /// Names the headers and never prints their values, nor what follows
    /// the path in the address: a service people sign in to can take its
    /// token in either.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = match self.url.find(['?', '#']) {
            Some(end) => format!("{}?<redacted>", &self.url[..end]),
            None => self.url.clone(),
        };
        let headers: BTreeMap<&str, &str> = self
            .headers
            .keys()
            .map(|name| (name.as_str(), "<redacted>"))
            .collect();
        f.debug_struct("StreamDescriptor")
            .field("url", &url)
            .field("headers", &headers)
            .field("codec", &self.codec)
            .field("bitrate_kbps", &self.bitrate_kbps)
            .field("duration", &self.duration)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl StreamDescriptor {
    /// A descriptor with only a URL, for tests and simple providers.
    pub fn from_url(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: BTreeMap::new(),
            codec: None,
            bitrate_kbps: None,
            duration: None,
            expires_at: None,
        }
    }

    /// Whether the URL has passed its expiry time.
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

/// A transport command for a provider-owned player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionCommand {
    /// Start or resume.
    Play,
    /// Pause.
    Pause,
    /// Stop and release the stream.
    Stop,
    /// Jump to a position.
    Seek(Duration),
    /// Set volume, 0.0 to 1.0.
    SetVolume(f32),
}

/// A player the provider drives itself.
///
/// Some services cannot hand out a plain stream URL: playback must go through
/// their own SDK or device. Such a provider returns a session and azmusic
/// sends it transport commands instead of opening a stream.
#[async_trait]
pub trait PlayerSession: Send + Sync {
    /// Carries out one transport command.
    async fn command(&self, command: SessionCommand) -> Result<()>;
    /// Current playback position.
    async fn position(&self) -> Result<Duration>;
}

/// The result of asking a provider to play a track.
pub enum Playback {
    /// A stream for azmusic's own audio engine. The common case.
    Stream(StreamDescriptor),
    /// A provider-owned player.
    Session(Box<dyn PlayerSession>),
}

impl fmt::Debug for Playback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream(stream) => f.debug_tuple("Stream").field(stream).finish(),
            Self::Session(_) => f.write_str("Session(..)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_names_the_headers_and_not_their_values() {
        let mut stream = StreamDescriptor::from_url("https://music.example/1");
        stream
            .headers
            .insert("Authorization".into(), "hunter2".into());
        let shown = format!("{:?}", Playback::Stream(stream));
        assert!(shown.contains("Authorization"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
    }

    #[test]
    fn debug_leaves_the_query_out_of_the_address() {
        for (url, wanted) in [
            (
                "https://music.example:4533/rest/stream.view?id=1&t=hunter2",
                "\"https://music.example:4533/rest/stream.view?<redacted>\"",
            ),
            (
                "https://music.example/1#hunter2",
                "\"https://music.example/1?<redacted>\"",
            ),
            ("file:///music/1.flac", "\"file:///music/1.flac\""),
        ] {
            let shown = format!("{:?}", StreamDescriptor::from_url(url));
            assert!(shown.contains(wanted), "{shown}");
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }
}
