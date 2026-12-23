// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What listeners wrote under a track.

use serde::{Deserialize, Serialize};

/// One comment on a track.
///
/// Everything here was written by a stranger or counted by the service.
/// Show it as plain text: never as markup, and never as a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    /// The service's id for the comment.
    pub id: String,
    /// Who wrote it, as the service shows them.
    pub author: String,
    /// Where the author's picture is, when there is one.
    pub author_avatar: Option<String>,
    /// Whether the author is the track's artist or the one who put it up.
    pub by_artist: bool,
    /// The words.
    pub text: String,
    /// How long ago it was written, in the service's own words:
    /// `7 years ago`.
    pub published: String,
    /// How many liked it, as the service writes it (`600`, `1.2K`). Empty
    /// when nobody did or the service does not say.
    pub likes: String,
    /// How many replies it has, as the service writes it. Empty when it
    /// has none. The replies themselves are not read.
    pub replies: String,
}

/// Some of a track's comments: the first of them, or a later part.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comments {
    /// How many comments the track has in all, as the service writes it
    /// (`318`, `1.2K`). Only the first part says.
    pub total: Option<String>,
    /// The comments, in the order the service gave them.
    pub comments: Vec<Comment>,
    /// What to hand back to the provider for the comments after these.
    /// `None` when these are the last. It means nothing to anyone else and
    /// stops working when the program ends.
    pub more: Option<String>,
}
