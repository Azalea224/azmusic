// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is playing, for the player bar.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]

use std::pin::Pin;
use std::time::Duration;

use azmusic_core::{Command, Event, PlayerSnapshot, PlayerStatus, RepeatMode};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use tokio::sync::broadcast::error::RecvError;

use crate::{context, format};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// The player's state and controls. QML reaches it as the singleton
        /// `Player`.
        ///
        /// `status` is one of `stopped`, `loading`, `playing` or `paused`.
        /// `position` and `duration` are in seconds; `duration` is 0 when
        /// unknown. `repeat` is one of `off`, `all` or `one`. `speed` is 1
        /// at normal speed. QML reads these properties and changes them
        /// only through the functions below.
        #[qobject]
        #[qml_element = "Player"]
        #[qml_singleton]
        #[qproperty(QString, status)]
        #[qproperty(bool, has_track, cxx_name = "hasTrack")]
        #[qproperty(QString, title)]
        #[qproperty(QString, artists)]
        #[qproperty(f64, position)]
        #[qproperty(f64, duration)]
        #[qproperty(QString, position_text, cxx_name = "positionText")]
        #[qproperty(QString, duration_text, cxx_name = "durationText")]
        #[qproperty(f64, volume)]
        #[qproperty(f64, speed)]
        #[qproperty(QString, repeat)]
        #[qproperty(QString, error)]
        type Player = super::PlayerRust;

        /// Plays if paused, pauses if playing.
        #[qinvokable]
        fn toggle(self: Pin<&mut Player>);

        /// Skips to the next track in the queue.
        #[qinvokable]
        fn next(self: Pin<&mut Player>);

        /// Goes back to the previous track, or to the start of this one.
        #[qinvokable]
        fn previous(self: Pin<&mut Player>);

        /// Jumps to a position, in seconds.
        #[qinvokable]
        fn seek(self: Pin<&mut Player>, seconds: f64);

        /// Sets the volume, from 0 to 1.
        #[qinvokable]
        #[cxx_name = "changeVolume"]
        fn change_volume(self: Pin<&mut Player>, volume: f64);

        /// Moves to the next repeat mode: off, the whole queue, one track.
        #[qinvokable]
        #[cxx_name = "cycleRepeat"]
        fn cycle_repeat(self: Pin<&mut Player>);

        /// Puts the playback speed back to normal.
        #[qinvokable]
        #[cxx_name = "resetSpeed"]
        fn reset_speed(self: Pin<&mut Player>);

        /// Clears the last error message.
        #[qinvokable]
        #[cxx_name = "dismissError"]
        fn dismiss_error(self: Pin<&mut Player>);
    }

    impl cxx_qt::Threading for Player {}
    impl cxx_qt::Initialize for Player {}
}

/// Backing data for [`qobject::Player`].
#[derive(Debug)]
pub struct PlayerRust {
    status: QString,
    has_track: bool,
    title: QString,
    artists: QString,
    position: f64,
    duration: f64,
    position_text: QString,
    duration_text: QString,
    volume: f64,
    speed: f64,
    repeat: QString,
    /// The mode behind `repeat`, for working out the next one.
    repeat_mode: RepeatMode,
    error: QString,
}

impl Default for PlayerRust {
    fn default() -> Self {
        Self {
            status: QString::from(status_name(PlayerStatus::Stopped)),
            has_track: false,
            title: QString::default(),
            artists: QString::default(),
            position: 0.0,
            duration: 0.0,
            position_text: QString::from(format::clock(Duration::ZERO)),
            duration_text: QString::default(),
            volume: 1.0,
            speed: 1.0,
            repeat: QString::from(repeat_name(RepeatMode::Off)),
            repeat_mode: RepeatMode::Off,
            error: QString::default(),
        }
    }
}

/// The name QML sees for each repeat mode.
fn repeat_name(repeat: RepeatMode) -> &'static str {
    match repeat {
        RepeatMode::Off => "off",
        RepeatMode::All => "all",
        RepeatMode::One => "one",
    }
}

/// The mode the repeat button moves to from `repeat`.
fn next_repeat(repeat: RepeatMode) -> RepeatMode {
    match repeat {
        RepeatMode::Off => RepeatMode::All,
        RepeatMode::All => RepeatMode::One,
        RepeatMode::One => RepeatMode::Off,
    }
}

/// The name QML sees for each status.
fn status_name(status: PlayerStatus) -> &'static str {
    match status {
        PlayerStatus::Stopped => "stopped",
        PlayerStatus::Loading => "loading",
        PlayerStatus::Playing => "playing",
        PlayerStatus::Paused => "paused",
    }
}

impl cxx_qt::Initialize for qobject::Player {
    /// Shows the current state, then follows the core's events for as long
    /// as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        self.as_mut().show(&context.app.snapshot());

        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::Player(snapshot)) => {
                        qt_thread.queue(move |player| player.show(&snapshot))
                    }
                    Ok(Event::Position(position)) => {
                        qt_thread.queue(move |player| player.show_position(position))
                    }
                    Ok(Event::Error(message)) => qt_thread
                        .queue(move |player| player.set_error(QString::from(message.as_str()))),
                    // Not the player bar's business.
                    Ok(_) => Ok(()),
                    // Some events were missed, so start again from the truth.
                    Err(RecvError::Lagged(_)) => {
                        let snapshot = context.app.snapshot();
                        qt_thread.queue(move |player| player.show(&snapshot))
                    }
                    Err(RecvError::Closed) => break,
                };
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

impl qobject::Player {
    /// Copies a snapshot of the core's player into the properties.
    fn show(mut self: Pin<&mut Self>, snapshot: &PlayerSnapshot) {
        self.as_mut()
            .set_status(QString::from(status_name(snapshot.status)));
        self.as_mut().set_has_track(snapshot.track.is_some());
        let (title, artists) = match &snapshot.track {
            Some(track) => (track.title.clone(), track.artist_line()),
            None => (String::new(), String::new()),
        };
        self.as_mut().set_title(QString::from(title));
        self.as_mut().set_artists(QString::from(artists));

        // Prefer what the engine measured; fall back to what the catalogue
        // says until the stream has loaded.
        let duration = snapshot
            .duration
            .or(snapshot.track.as_ref().and_then(|t| t.duration));
        self.as_mut()
            .set_duration(duration.map_or(0.0, |d| d.as_secs_f64()));
        self.as_mut().set_duration_text(QString::from(
            duration.map(format::clock).unwrap_or_default(),
        ));
        self.as_mut().set_volume(f64::from(snapshot.volume));
        self.as_mut().set_speed(f64::from(snapshot.speed));
        self.as_mut()
            .set_repeat(QString::from(repeat_name(snapshot.repeat)));
        self.as_mut().rust_mut().repeat_mode = snapshot.repeat;
        self.show_position(snapshot.position);
    }

    fn show_position(mut self: Pin<&mut Self>, position: Duration) {
        self.as_mut().set_position(position.as_secs_f64());
        self.as_mut()
            .set_position_text(QString::from(format::clock(position)));
    }

    /// Sends a command to the core without blocking the Qt thread.
    fn send(&self, command: Command) {
        let Some(context) = context::get() else {
            return;
        };
        context.runtime.spawn(async move {
            // Failures reach the interface as an `Event::Error` from the
            // core, so they are only logged here.
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "command failed");
            }
        });
    }

    /// Plays if paused, pauses if playing.
    pub fn toggle(self: Pin<&mut Self>) {
        self.send(Command::TogglePlayPause);
    }

    /// Skips to the next track.
    pub fn next(self: Pin<&mut Self>) {
        self.send(Command::Next);
    }

    /// Goes back a track.
    pub fn previous(self: Pin<&mut Self>) {
        self.send(Command::Previous);
    }

    /// Jumps to a position, in seconds.
    pub fn seek(self: Pin<&mut Self>, seconds: f64) {
        if seconds.is_finite() && seconds >= 0.0 {
            self.send(Command::Seek(Duration::from_secs_f64(seconds)));
        }
    }

    /// Sets the volume, from 0 to 1.
    pub fn change_volume(self: Pin<&mut Self>, volume: f64) {
        if volume.is_finite() {
            // Narrowing is fine: the value is clamped to 0..=1 first.
            #[allow(clippy::cast_possible_truncation)]
            let volume = volume.clamp(0.0, 1.0) as f32;
            self.send(Command::SetVolume(volume));
        }
    }

    /// Moves to the next repeat mode.
    pub fn cycle_repeat(self: Pin<&mut Self>) {
        self.send(Command::SetRepeat(next_repeat(self.repeat_mode)));
    }

    /// Puts the playback speed back to normal.
    pub fn reset_speed(self: Pin<&mut Self>) {
        self.send(Command::SetSpeed(1.0));
    }

    /// Clears the last error message.
    pub fn dismiss_error(self: Pin<&mut Self>) {
        self.set_error(QString::default());
    }
}
