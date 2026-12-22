// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning a track id into a playable stream.
//!
//! This is split from [`crate::Provider`] on purpose. For services like
//! YouTube Music, finding the audio URL is the part that breaks whenever the
//! service changes, so it sits behind its own trait where it can be swapped
//! or updated without touching the rest of the provider.

use async_trait::async_trait;
use azmusic_model::TrackId;
use serde::{Deserialize, Serialize};

use crate::{Result, StreamDescriptor};

/// How much bitrate to ask for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioQuality {
    /// Smallest stream available.
    Low,
    /// The service's standard quality.
    #[default]
    Normal,
    /// The best stream this account may play.
    High,
}

/// Preferences for one resolve call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolveOptions {
    /// Requested quality.
    pub quality: AudioQuality,
}

/// Finds the audio stream for a track.
#[async_trait]
pub trait StreamResolver: Send + Sync {
    /// A short name for logs and the diagnostics page, such as `yt-dlp`.
    fn name(&self) -> &str;

    /// The resolver's version, if it can tell. Shown in diagnostics so users
    /// can see whether an update is available.
    async fn version(&self) -> Result<Option<String>> {
        Ok(None)
    }

    /// Resolves `track` to a stream.
    async fn resolve(&self, track: &TrackId, options: &ResolveOptions) -> Result<StreamDescriptor>;
}
