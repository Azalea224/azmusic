// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning a track id into a playable stream.
//!
//! This is split from [`crate::Provider`] on purpose. For services like
//! YouTube Music, finding the audio URL is the part that breaks whenever the
//! service changes, so it sits behind its own trait where it can be swapped
//! or updated without touching the rest of the provider.

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::TrackId;
use serde::{Deserialize, Serialize};

use crate::{Capability, ProviderError, Requirement, Result, SaveTarget, StreamDescriptor};

/// How much bitrate to ask for. A wish, not a promise: a resolver gives
/// the nearest stream the service has for the track and the listener, and
/// always some stream rather than none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioQuality {
    /// A small stream, to save data: what a service calls low.
    Low,
    /// The service's standard quality.
    #[default]
    Normal,
    /// The best stream this listener may play, which for most services
    /// is better than [`AudioQuality::Normal`] only for a paying member
    /// asked for as the account ([`ResolveOptions::as_account`]).
    High,
}

/// Preferences for one resolve call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveOptions {
    /// Requested quality.
    pub quality: AudioQuality,
    /// Ask as the signed-in account, where the provider can and someone
    /// is signed in. It is what a service wants before it gives out what
    /// only subscribers may hear, and sometimes before it gives out
    /// anything. Off unless the user chose it: the account's sign-in is
    /// then handed to the resolver.
    pub as_account: bool,
    /// A Netscape-format cookies file to ask with. A provider fills this
    /// in for its own resolver when `as_account` is set; nobody else does.
    pub cookies_file: Option<PathBuf>,
    /// How long the track is, as far as whoever asks knows. A service
    /// may give a listener who does not pay only the beginning of one,
    /// and its provider can tell by this.
    pub length: Option<Duration>,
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

    /// What the resolver needs that azmusic does not bring along, such as
    /// a program of the system's, and whether each is there. Found out
    /// without asking the service anything, so it can be asked at start-up
    /// and as often as the user likes. Nothing, unless the resolver says
    /// otherwise.
    async fn requirements(&self) -> Vec<Requirement> {
        Vec::new()
    }

    /// Resolves `track` to a stream.
    async fn resolve(&self, track: &TrackId, options: &ResolveOptions) -> Result<StreamDescriptor>;

    /// Fetches `track`'s audio into a file and says where it is:
    /// [`SaveTarget::audio`] with the extension of what was fetched. The
    /// rules of [`SaveTarget`] hold for a resolver as for a provider. A
    /// resolver that only finds streams does not have this.
    async fn download(
        &self,
        _track: &TrackId,
        _target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<PathBuf> {
        Err(ProviderError::Unsupported(Capability::Saving))
    }
}
