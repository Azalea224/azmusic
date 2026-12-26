// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a provider is told of how far a track was listened to, and what
//! it answers when it is given a list of shows to follow.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How far into a track the listener got, as
/// [`Provider::note_position`](crate::Provider::note_position) is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listened {
    /// It is playing and has got this far. Told every quarter of a
    /// minute at most; a provider may keep it in its own time.
    SoFar(Duration),
    /// Playback left it here: it was paused, stopped or replaced, or
    /// azmusic is closing. To be kept now.
    LeftAt(Duration),
    /// It played to its end. There is no place in it to go on from.
    ToTheEnd,
}

/// How [`Provider::import_subscriptions`](crate::Provider::import_subscriptions)
/// went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// How many shows are followed now that were not.
    pub added: u32,
    /// How many of the list were followed already, or were in it twice.
    pub already: u32,
    /// How many there was no room for.
    pub left_out: u32,
}
