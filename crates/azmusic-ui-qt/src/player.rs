// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is playing, for the player bar.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]

use std::pin::Pin;
use std::time::Duration;

use azmusic_core::settings::SPEED_RANGE;
use azmusic_core::{Command, Event, Heard, PlayerSnapshot, PlayerStatus, RepeatMode};
use azmusic_model::LikeStatus;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;

use crate::{context, format};

/// The width, in pixels, the picture in the player bar is asked for at.
const ART_PX: u32 = 96;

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
        /// at normal speed, which is the only one there is while the track
        /// plays in the service's own player (`ownPlayer`) or is a broadcast
        /// (`live`), which has no length either: `duration` is then 0 and
        /// `durationText` empty. `volume` runs from 0 to 1 and `volumePercent`
        /// is the same as a whole number from 0 to 100. `trackId` is the id of the track, `art` the
        /// address of its picture, and `artistId` and `albumId` the pages
        /// it leads to, each empty when there is none. QML reads these properties and changes them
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
        #[qproperty(f64, volume_percent, cxx_name = "volumePercent")]
        #[qproperty(f64, speed)]
        #[qproperty(bool, own_player, cxx_name = "ownPlayer")]
        #[qproperty(bool, live)]
        #[qproperty(QString, art)]
        #[qproperty(QString, track_id, cxx_name = "trackId")]
        #[qproperty(QString, artist_id, cxx_name = "artistId")]
        #[qproperty(QString, album_id, cxx_name = "albumId")]
        #[qproperty(QString, repeat)]
        #[qproperty(bool, shuffle)]
        #[qproperty(bool, liked)]
        #[qproperty(bool, disliked)]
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

        /// Sets the volume as a percentage, from 0 to 100. Fractions are
        /// rounded to the nearest whole one.
        #[qinvokable]
        #[cxx_name = "changeVolumePercent"]
        fn change_volume_percent(self: Pin<&mut Player>, percent: f64);

        /// Silences the player, or puts the volume back to what it was
        /// before. There is no silence apart from a volume of 0, which is
        /// what every other client of the player sees and what is kept.
        #[qinvokable]
        #[cxx_name = "toggleMute"]
        fn toggle_mute(self: Pin<&mut Player>);

        /// Sets the playback speed, where 1 is normal. A speed outside
        /// what the player can do is ignored.
        #[qinvokable]
        #[cxx_name = "changeSpeed"]
        fn change_speed(self: Pin<&mut Player>, speed: f64);

        /// Moves to the next repeat mode: off, the whole queue, one track.
        #[qinvokable]
        #[cxx_name = "cycleRepeat"]
        fn cycle_repeat(self: Pin<&mut Player>);

        /// Shuffles the queue, or puts it back in order.
        #[qinvokable]
        #[cxx_name = "toggleShuffle"]
        fn toggle_shuffle(self: Pin<&mut Player>);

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
    volume_percent: f64,
    /// What the volume goes back to after a silence.
    loudness: Loudness,
    speed: f64,
    own_player: bool,
    live: bool,
    art: QString,
    track_id: QString,
    artist_id: QString,
    album_id: QString,
    repeat: QString,
    /// The mode behind `repeat`, for working out the next one.
    repeat_mode: RepeatMode,
    shuffle: bool,
    /// Whether the signed-in user has liked the track that is playing.
    liked: bool,
    /// Whether they have disliked it. Never set together with `liked`.
    disliked: bool,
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
            volume_percent: 100.0,
            loudness: Loudness::default(),
            speed: 1.0,
            own_player: false,
            live: false,
            art: QString::default(),
            track_id: QString::default(),
            artist_id: QString::default(),
            album_id: QString::default(),
            repeat: QString::from(repeat_name(RepeatMode::Off)),
            repeat_mode: RepeatMode::Off,
            shuffle: false,
            liked: false,
            disliked: false,
            error: QString::default(),
        }
    }
}

/// A volume from 0 to 1 as a whole percentage.
fn percent_of(volume: f32) -> f64 {
    (f64::from(volume.clamp(0.0, 1.0)) * 100.0).round()
}

/// The volume, from 0 to 1, for a percentage; `None` for one that is not
/// a number. A fraction is rounded to the nearest whole percentage, and
/// anything outside 0 to 100 is brought inside.
fn volume_of(percent: f64) -> Option<f32> {
    if percent.is_nan() {
        return None;
    }
    // Narrowing is fine: the value is a whole number from 0 to 100.
    #[allow(clippy::cast_possible_truncation)]
    let whole = percent.round().clamp(0.0, 100.0) as f32;
    Some(whole / 100.0)
}

/// The volume the loudspeaker button gives back when nobody knows what it
/// was: azmusic was started with a volume of 0.
const UNKNOWN_BEFORE: f64 = 50.0;
/// The least it gives back when the volume was not silenced with the
/// button: a slider drawn to 0 passes 2 and 1 on its way, and going back
/// to those would look like nothing had happened.
const LEAST_BEFORE: f64 = 10.0;

/// What the volume was before it was 0, in percent.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Loudness {
    /// What it was when the button was pressed, while that silence lasts.
    pressed: Option<f64>,
    /// The last one heard that was not silence.
    last: Option<f64>,
}

impl Loudness {
    /// The volume is now `percent`, whoever set it.
    fn heard(&mut self, percent: f64) {
        if percent > 0.0 {
            self.pressed = None;
            self.last = Some(percent);
        }
    }

    /// What to set the volume to when the button is pressed at `percent`.
    fn press(&mut self, percent: f64) -> f64 {
        if percent > 0.0 {
            self.pressed = Some(percent);
            return 0.0;
        }
        self.pressed
            .or(self.last.map(|last| last.max(LEAST_BEFORE)))
            .unwrap_or(UNKNOWN_BEFORE)
    }
}

/// The speed to ask the player for, or `None` for one it cannot do.
/// Rounded to hundredths, so that 1.1 is kept and shown as 1.1.
fn speed_of(speed: f64) -> Option<f32> {
    if !speed.is_finite() {
        return None;
    }
    // Narrowing is fine: the range is checked below.
    #[allow(clippy::cast_possible_truncation)]
    let speed = ((speed * 100.0).round() / 100.0) as f32;
    SPEED_RANGE.contains(&speed).then_some(speed)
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
        // The player bar is where a failure is shown, so it is the one
        // that takes what was reported before there was a window. The
        // last of them is the one that stays on show. Asked for before
        // the player is read, or a change between the two is missed.
        let (mut events, early) = context.app.subscribe_from_the_start();
        self.as_mut().show(&context.app.snapshot());
        if let Some(message) = early.last() {
            self.as_mut().set_error(QString::from(message.as_str()));
        }
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Some(Heard::Event(Event::Player(snapshot))) => {
                        qt_thread.queue(move |player| player.show(&snapshot))
                    }
                    Some(Heard::Event(Event::Position(position))) => {
                        qt_thread.queue(move |player| player.show_position(position))
                    }
                    Some(Heard::Event(Event::Error(message))) => qt_thread
                        .queue(move |player| player.set_error(QString::from(message.as_str()))),
                    // Not the player bar's business.
                    Some(Heard::Event(_)) => Ok(()),
                    // Some events were missed, so start again from the
                    // truth. A failure among them is still to come.
                    Some(Heard::Missed) => {
                        let snapshot = context.app.snapshot();
                        qt_thread.queue(move |player| player.show(&snapshot))
                    }
                    None => break,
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
        // The picture, and the pages the track leads to, for the player
        // bar. Empty when the track has none.
        let track = snapshot.track.as_ref();
        let art = track.and_then(|track| track.artwork.best_for(ART_PX));
        self.as_mut()
            .set_art(QString::from(art.map_or("", |art| art.url.as_str())));
        let id = track.map(|track| track.id.to_string()).unwrap_or_default();
        self.as_mut().set_track_id(QString::from(id));
        self.as_mut()
            .set_liked(track.is_some_and(|track| track.like == LikeStatus::Liked));
        self.as_mut()
            .set_disliked(track.is_some_and(|track| track.like == LikeStatus::Disliked));
        let artist = track
            .and_then(|track| track.artists.iter().find_map(|artist| artist.id.as_ref()))
            .map(ToString::to_string)
            .unwrap_or_default();
        self.as_mut().set_artist_id(QString::from(artist));
        let album = track
            .and_then(|track| track.album.as_ref()?.id.as_ref())
            .map(ToString::to_string)
            .unwrap_or_default();
        self.as_mut().set_album_id(QString::from(album));

        // Prefer what the engine measured; fall back to what the catalogue
        // says until the stream has loaded. A broadcast has no length,
        // whatever its catalogue says.
        let duration = snapshot
            .duration
            .or(snapshot.track.as_ref().and_then(|t| t.duration))
            .filter(|_| !snapshot.live);
        self.as_mut()
            .set_duration(duration.map_or(0.0, |d| d.as_secs_f64()));
        self.as_mut().set_duration_text(QString::from(
            duration.map(format::clock).unwrap_or_default(),
        ));
        self.as_mut().set_volume(f64::from(snapshot.volume));
        self.as_mut()
            .set_volume_percent(percent_of(snapshot.volume));
        self.as_mut()
            .rust_mut()
            .loudness
            .heard(percent_of(snapshot.volume));
        // Through hundredths, so that 1.1 kept as a 32-bit number is not
        // shown as 1.10000002.
        let speed = (f64::from(snapshot.speed) * 100.0).round() / 100.0;
        self.as_mut().set_speed(speed);
        self.as_mut().set_own_player(snapshot.own_player);
        self.as_mut().set_live(snapshot.live);
        self.as_mut()
            .set_repeat(QString::from(repeat_name(snapshot.repeat)));
        self.as_mut().rust_mut().repeat_mode = snapshot.repeat;
        self.as_mut().set_shuffle(snapshot.shuffle);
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

    /// Sets the volume as a percentage, from 0 to 100.
    pub fn change_volume_percent(mut self: Pin<&mut Self>, percent: f64) {
        if let Some(volume) = volume_of(percent) {
            // Shown at once, not when the core answers: several wheel
            // notches in a row each start from the one before.
            self.as_mut().set_volume(f64::from(volume));
            self.as_mut().set_volume_percent(percent_of(volume));
            self.as_mut().rust_mut().loudness.heard(percent_of(volume));
            self.send(Command::SetVolume(volume));
        }
    }

    /// Silences the player, or puts the volume back.
    pub fn toggle_mute(mut self: Pin<&mut Self>) {
        let now = self.volume_percent;
        let next = self.as_mut().rust_mut().loudness.press(now);
        self.change_volume_percent(next);
    }

    /// Sets the playback speed, where 1 is normal.
    pub fn change_speed(self: Pin<&mut Self>, speed: f64) {
        if let Some(speed) = speed_of(speed) {
            self.send(Command::SetSpeed(speed));
        }
    }

    /// Moves to the next repeat mode.
    pub fn cycle_repeat(self: Pin<&mut Self>) {
        self.send(Command::SetRepeat(next_repeat(self.repeat_mode)));
    }

    /// Shuffles the queue, or puts it back in order.
    pub fn toggle_shuffle(self: Pin<&mut Self>) {
        self.send(Command::SetShuffle(!self.shuffle));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_is_shown_and_taken_as_a_whole_percentage() {
        assert_eq!(percent_of(0.37), 37.0);
        assert_eq!(percent_of(0.0), 0.0);
        assert_eq!(percent_of(1.0), 100.0);
        assert_eq!(percent_of(0.375), 38.0);
        assert_eq!(percent_of(7.0), 100.0);

        assert_eq!(volume_of(37.0), Some(0.37));
        assert_eq!(volume_of(36.6), Some(0.37));
        assert_eq!(volume_of(-3.0), Some(0.0));
        assert_eq!(volume_of(250.0), Some(1.0));
        assert_eq!(volume_of(f64::NAN), None);
        // Every whole percentage comes back as itself, so a step of one
        // never sticks.
        for percent in 0..=100 {
            let volume = volume_of(f64::from(percent)).expect("a number");
            assert_eq!(percent_of(volume), f64::from(percent));
        }
    }

    #[test]
    fn the_loudspeaker_gives_back_the_volume_it_took() {
        let mut loudness = Loudness::default();
        loudness.heard(37.0);
        assert_eq!(loudness.press(37.0), 0.0);
        // The player says that it is silent now, more than once.
        loudness.heard(0.0);
        loudness.heard(0.0);
        assert_eq!(loudness.press(0.0), 37.0);

        // However quiet it was.
        loudness.heard(3.0);
        assert_eq!(loudness.press(3.0), 0.0);
        assert_eq!(loudness.press(0.0), 3.0);

        // A volume set in between is the one that counts.
        loudness.heard(3.0);
        assert_eq!(loudness.press(3.0), 0.0);
        loudness.heard(60.0);
        assert_eq!(loudness.press(60.0), 0.0);
        assert_eq!(loudness.press(0.0), 60.0);
    }

    #[test]
    fn a_silence_the_loudspeaker_did_not_make_can_be_ended_with_it() {
        // Started with a volume of 0: nothing is known.
        let mut loudness = Loudness::default();
        loudness.heard(0.0);
        assert_eq!(loudness.press(0.0), UNKNOWN_BEFORE);

        // Slid down to nothing, by way of everything in between.
        for percent in [60.0, 31.0, 4.0, 1.0, 0.0] {
            loudness.heard(percent);
        }
        assert_eq!(loudness.press(0.0), LEAST_BEFORE);

        // Set to nothing in one go.
        loudness.heard(45.0);
        loudness.heard(0.0);
        assert_eq!(loudness.press(0.0), 45.0);
    }

    #[test]
    fn a_speed_the_player_cannot_do_is_not_asked_for() {
        assert_eq!(speed_of(1.0), Some(1.0));
        assert_eq!(speed_of(1.75), Some(1.75));
        assert_eq!(speed_of(1.004), Some(1.0));
        assert_eq!(speed_of(0.25), Some(0.25));
        assert_eq!(speed_of(4.0), Some(4.0));
        assert_eq!(speed_of(0.1), None);
        assert_eq!(speed_of(4.5), None);
        assert_eq!(speed_of(f64::INFINITY), None);
    }
}
