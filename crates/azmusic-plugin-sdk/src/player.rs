// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Reading and controlling playback.
//!
//! [`state`] needs the `player` permission and the other functions need
//! `player_control`. Without the permission nothing fails: [`state`] says
//! nothing is playing and the control functions do nothing.

use crate::PlayerState;
use crate::bindings::azmusic::plugin::player as host;

/// What the player is doing now.
///
/// Most plugins do not need to ask: [`Plugin::player_changed`](crate::Plugin::player_changed)
/// is called with the same value whenever it changes.
pub fn state() -> PlayerState {
    host::state()
}

/// Resumes playback.
pub fn play() {
    host::play();
}

/// Pauses playback.
pub fn pause() {
    host::pause();
}

/// Moves on to the next track in the queue.
pub fn next() {
    host::next();
}

/// Goes back to the previous track.
pub fn previous() {
    host::previous();
}

/// Moves to a position in the current track, in milliseconds.
pub fn seek(position_ms: u64) {
    host::seek(position_ms);
}

/// Sets the volume, from 0.0 to 1.0.
pub fn set_volume(volume: f32) {
    host::set_volume(volume);
}

/// Sets the playback speed, where 1.0 is normal.
pub fn set_speed(speed: f32) {
    host::set_speed(speed);
}
