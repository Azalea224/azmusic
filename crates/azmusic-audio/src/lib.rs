// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Audio output.
//!
//! [`AudioEngine`] is the one interface the core uses to make sound. The real
//! implementation wraps libmpv (added in milestone 1); [`NullEngine`] makes no
//! sound and exists so the core, the UI and CI can run without an audio
//! device.

mod null;

use std::time::Duration;

use azmusic_provider::StreamDescriptor;
use tokio::sync::broadcast;

pub use null::NullEngine;

#[cfg(feature = "mpv")]
mod mpv;
#[cfg(feature = "mpv")]
mod pieces;
#[cfg(feature = "mpv")]
mod relay;
#[cfg(test)]
#[cfg(feature = "mpv")]
mod stand_in;
#[cfg(feature = "mpv")]
pub use mpv::{MpvEngine, MpvOptions};

/// Why the engine could not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    /// The stream could not be opened or decoded.
    #[error("could not play the stream: {0}")]
    Stream(String),
    /// No output device is available.
    #[error("no audio output device: {0}")]
    Device(String),
    /// A command needs a loaded stream and there is none.
    #[error("nothing is loaded")]
    NothingLoaded,
    /// A value was out of range, such as a negative speed.
    #[error("invalid value: {0}")]
    InvalidValue(String),
}

/// What the engine is doing right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineState {
    /// Nothing loaded.
    #[default]
    Idle,
    /// A stream is loading or rebuffering.
    Buffering,
    /// Audio is playing.
    Playing,
    /// Loaded and paused.
    Paused,
}

/// Something the engine reports while it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    /// The engine moved to a new state.
    State(EngineState),
    /// Playback position. Sent about once a second while playing, and after
    /// every seek.
    Position(Duration),
    /// The length of the loaded stream became known.
    Duration(Duration),
    /// The stream played to its end and nothing was waiting to follow it.
    Finished,
    /// The stream played to its end and the engine went straight on to the
    /// one it was given with [`AudioEngine::queue_next`], whose address
    /// this is. Nothing was unloaded in between.
    Advanced(String),
    /// Playback stopped because of an error.
    Failed(AudioError),
}

/// Plays audio streams.
///
/// Commands return as soon as they are accepted; results arrive as
/// [`AudioEvent`]s. Implementations are shared between threads.
pub trait AudioEngine: Send + Sync {
    /// Replaces whatever is loaded with `stream`. Playback starts when
    /// `autoplay` is true, otherwise the engine waits in `Paused`.
    ///
    /// Of every stream it is handed this way an engine sends a
    /// [`AudioEvent::State`] other than idle before it sends
    /// [`AudioEvent::Duration`], [`AudioEvent::Finished`] or
    /// [`AudioEvent::Failed`] about it. The core relies on that to tell
    /// what is said of a stream from what was still on its way about the
    /// one before.
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError>;

    /// Resumes playback.
    fn play(&self) -> Result<(), AudioError>;

    /// Pauses playback.
    fn pause(&self) -> Result<(), AudioError>;

    /// Stops and unloads the stream.
    fn stop(&self) -> Result<(), AudioError>;

    /// Jumps to `position`.
    fn seek(&self, position: Duration) -> Result<(), AudioError>;

    /// Sets volume from 0.0 (silent) to 1.0 (full). Values are clamped.
    fn set_volume(&self, volume: f32) -> Result<(), AudioError>;

    /// Sets playback speed, where 1.0 is normal. Must be between 0.25 and 4.0.
    fn set_speed(&self, speed: f32) -> Result<(), AudioError>;

    /// Says which stream plays when the loaded one ends, so the engine can
    /// open it ahead of time and go from one to the other without a gap.
    /// `None` takes back what was said. Loading or stopping takes it back
    /// too.
    ///
    /// An engine that goes on by itself reports [`AudioEvent::Advanced`]
    /// in place of [`AudioEvent::Finished`]. One that cannot may ignore
    /// this, which is what happens by default: it reports `Finished` and is
    /// handed the next stream with [`AudioEngine::load`] as before.
    fn queue_next(&self, stream: Option<&StreamDescriptor>) -> Result<(), AudioError> {
        let _ = stream;
        Ok(())
    }

    /// What the engine is and where its sound goes, in a few words for
    /// the diagnostics page, such as `mpv 0.40.0, output: pipewire`.
    fn describe(&self) -> String {
        "unknown".into()
    }

    /// A new receiver of engine events.
    fn subscribe(&self) -> broadcast::Receiver<AudioEvent>;
}
