// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The lyrics the music service itself has for the track that is loaded.
//! Needs the `service_lyrics` permission.
//!
//! This is for a plugin that shows lyrics and wants something to fall back
//! on when its own sources have nothing. Most services give the words
//! without times, so expect [`Line::at_ms`] to be `None`.
//!
//! [`service`] asks the music service and does not return until it has
//! answered, which can take seconds. Call it when the user wants to see
//! the lyrics, not for every track that plays. The host keeps the answer,
//! so asking again about the same track costs nothing.
//!
//! ```no_run
//! use azmusic_plugin_sdk::{lyrics, player, ui};
//!
//! let Some(track) = player::state().track else { return };
//! match lyrics::service(&track.id) {
//!     Ok(Some(found)) => {
//!         let lines = found.lines.into_iter().map(|line| line.text).collect();
//!         ui::render(
//!             ui::Slot::Overlay,
//!             vec![ui::lines(lines, None), ui::text(found.source)],
//!         );
//!     }
//!     Ok(None) => ui::render(ui::Slot::Overlay, vec![ui::text("No lyrics")]),
//!     Err(error) => azmusic_plugin_sdk::warn!("no lyrics: {error}"),
//! }
//! ```

use std::fmt;

use crate::bindings::azmusic::plugin::lyrics as host;

pub use host::{Line, LyricsError, ServiceLyrics};

/// Why [`service`] has no answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub LyricsError);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            LyricsError::NotAllowed => {
                f.write_str("not allowed: plugin.toml does not ask for service_lyrics")
            }
            LyricsError::NotCurrent => f.write_str("that track is not the one loaded"),
            LyricsError::Failed(why) => write!(f, "failed: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// The service's lyrics for the track that is loaded. `track` is its id,
/// as [`Track::id`](crate::Track) gives it: the host answers only for the
/// loaded track, and naming it means a plugin that was a moment behind is
/// told so ([`LyricsError::NotCurrent`]) instead of being handed the next
/// track's words.
///
/// `Ok(None)` means the service has no lyrics for the track.
pub fn service(track: &str) -> Result<Option<ServiceLyrics>, Error> {
    host::service(track).map_err(Error)
}

/// Whether every line says when it is sung, so that the one being sung can
/// be picked out. Lyrics with no lines are not timed.
pub fn is_timed(lyrics: &ServiceLyrics) -> bool {
    !lyrics.lines.is_empty() && lyrics.lines.iter().all(|line| line.at_ms.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lyrics(times: &[Option<u64>]) -> ServiceLyrics {
        ServiceLyrics {
            lines: times
                .iter()
                .map(|at_ms| Line {
                    at_ms: *at_ms,
                    text: "la".to_owned(),
                })
                .collect(),
            source: "Source: Somebody".to_owned(),
        }
    }

    #[test]
    fn lyrics_are_timed_only_when_every_line_is() {
        assert!(is_timed(&lyrics(&[Some(0), Some(1500)])));
        assert!(!is_timed(&lyrics(&[Some(0), None])));
        assert!(!is_timed(&lyrics(&[None, None])));
        assert!(!is_timed(&lyrics(&[])));
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(
            Error(LyricsError::NotCurrent).to_string(),
            "that track is not the one loaded"
        );
        assert_eq!(
            Error(LyricsError::Failed("no network".to_owned())).to_string(),
            "failed: no network"
        );
    }
}
