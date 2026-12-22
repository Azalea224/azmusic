// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lyrics, plain or time-synced.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// One line of synced lyrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    /// When the line starts, measured from the start of the track.
    pub start: Duration,
    /// The words. May be empty for an instrumental gap.
    pub text: String,
}

/// The text of the lyrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsBody {
    /// Unsynced text.
    Plain(String),
    /// Lines with start times, sorted by `start`.
    Synced(Vec<LyricLine>),
}

/// Lyrics for one track, with where they came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
    /// The text.
    pub body: LyricsBody,
    /// Human-readable source, such as `LRCLIB`, shown as attribution.
    pub source: String,
}

impl Lyrics {
    /// The index of the line being sung at `position`, or `None` for plain
    /// lyrics and for positions before the first line.
    pub fn line_at(&self, position: Duration) -> Option<usize> {
        match &self.body {
            LyricsBody::Plain(_) => None,
            LyricsBody::Synced(lines) => lines
                .partition_point(|line| line.start <= position)
                .checked_sub(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_current_line() {
        let line = |s: u64, t: &str| LyricLine {
            start: Duration::from_secs(s),
            text: t.into(),
        };
        let lyrics = Lyrics {
            body: LyricsBody::Synced(vec![line(5, "one"), line(10, "two"), line(20, "three")]),
            source: "test".into(),
        };
        assert_eq!(lyrics.line_at(Duration::from_secs(0)), None);
        assert_eq!(lyrics.line_at(Duration::from_secs(5)), Some(0));
        assert_eq!(lyrics.line_at(Duration::from_secs(19)), Some(1));
        assert_eq!(lyrics.line_at(Duration::from_secs(500)), Some(2));
    }
}
