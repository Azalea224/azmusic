// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Streams that were found a short while ago, kept to be used again.
//!
//! Finding where a track's audio is can take seconds: for YouTube Music it
//! means running yt-dlp. The answer stays good for hours, so the core keeps
//! the last few. That is what makes repeating a track, going back to one,
//! and moving on to a track whose stream was found ahead of time quick.
//!
//! Only the address is kept, never the audio.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use azmusic_model::TrackId;
use azmusic_provider::StreamDescriptor;
use tokio::sync::OnceCell;

/// How many streams are kept. The one playing, the next and the previous
/// are the ones that matter; the rest is room for skipping about.
const CAPACITY: usize = 8;

/// A stream must stay usable this long after the track would end, so a
/// track started from a kept stream can be heard to its end.
const MARGIN: Duration = Duration::from_secs(60);

/// The length assumed for a track that does not say how long it is. A
/// song nearly always says; what does not is, as a rule, an episode of a
/// podcast found by a search, and those run long.
const UNKNOWN_LENGTH: Duration = Duration::from_secs(2 * 60 * 60);

/// The most time a stream is ever asked to have left. A stream lasts some
/// six hours from when it is found, so a track longer than this could
/// never be given one that "fits": it would be asked about afresh every
/// time it came up, and get nothing better than it had.
const MOST_NEEDED: Duration = Duration::from_secs(4 * 60 * 60);

/// How long a stream that does not say when it expires is trusted.
const UNDATED_FOR: Duration = Duration::from_secs(30 * 60);

/// A stream and when it was found.
#[derive(Debug)]
pub(crate) struct Kept {
    pub(crate) stream: StreamDescriptor,
    found: Instant,
}

impl Kept {
    pub(crate) fn new(stream: StreamDescriptor) -> Self {
        Self {
            stream,
            found: Instant::now(),
        }
    }

    /// Whether a track of this length, started now, could be played to its
    /// end from this stream.
    fn usable(&self, length: Option<Duration>, now: SystemTime) -> bool {
        match self.stream.expires_at {
            Some(expires_at) => {
                let needed = length
                    .unwrap_or(UNKNOWN_LENGTH)
                    .saturating_add(MARGIN)
                    .min(MOST_NEEDED);
                expires_at
                    .duration_since(now)
                    .is_ok_and(|left| left > needed)
            }
            None => self.found.elapsed() < UNDATED_FOR,
        }
    }
}

/// The place one track's stream is put when found. Everyone who wants the
/// stream waits on the same place, so it is looked for once however many
/// ask, and a search that fails leaves it empty for the next to try.
pub(crate) type Place = Arc<OnceCell<Kept>>;

/// The streams kept, most recently wanted last.
#[derive(Debug, Default)]
pub(crate) struct Streams {
    places: Vec<(TrackId, Place)>,
}

impl Streams {
    /// The place for this track's stream: filled if a stream found earlier
    /// can still be used, and otherwise empty or being filled.
    pub(crate) fn place(&mut self, id: &TrackId, length: Option<Duration>) -> Place {
        self.place_at(id, length, SystemTime::now())
    }

    fn place_at(&mut self, id: &TrackId, length: Option<Duration>, now: SystemTime) -> Place {
        let kept = self
            .places
            .iter()
            .position(|(known, _)| known == id)
            .map(|index| self.places.remove(index).1)
            .filter(|place| place.get().is_none_or(|kept| kept.usable(length, now)));
        let place = kept.unwrap_or_default();
        self.places.push((id.clone(), place.clone()));
        if self.places.len() > CAPACITY {
            self.places.remove(0);
        }
        place
    }

    /// Whether a usable stream for this track is already here.
    pub(crate) fn has(&self, id: &TrackId, length: Option<Duration>) -> bool {
        let now = SystemTime::now();
        self.places.iter().any(|(known, place)| {
            known == id && place.get().is_some_and(|kept| kept.usable(length, now))
        })
    }

    /// The stream kept for this track, if one is here and still usable.
    /// Unlike [`Streams::place`] this neither waits nor counts as wanting
    /// the stream.
    pub(crate) fn kept(&self, id: &TrackId, length: Option<Duration>) -> Option<StreamDescriptor> {
        let now = SystemTime::now();
        self.places
            .iter()
            .filter(|(known, _)| known == id)
            .find_map(|(_, place)| place.get())
            .filter(|kept| kept.usable(length, now))
            .map(|kept| kept.stream.clone())
    }

    /// Drops everything kept, because streams are now to be asked for in
    /// another way.
    pub(crate) fn clear(&mut self) {
        self.places.clear();
    }

    /// Drops what is kept for a track, because it turned out not to work.
    pub(crate) fn forget(&mut self, id: &TrackId) {
        self.places.retain(|(known, _)| known != id);
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::ProviderId;

    use super::*;

    fn id(raw: &str) -> TrackId {
        let provider = ProviderId::new("fake").expect("a valid provider id");
        TrackId::new(provider, raw).expect("a valid track id")
    }

    fn filled(streams: &mut Streams, raw: &str, expires_in: Option<Duration>) {
        let mut stream = StreamDescriptor::from_url(format!("fake://{raw}"));
        stream.expires_at = expires_in.map(|left| SystemTime::now() + left);
        streams
            .place(&id(raw), None)
            .set(Kept::new(stream))
            .expect("the place was empty");
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_stream_is_kept_while_the_track_fits_before_it_expires() {
        let mut streams = Streams::default();
        filled(&mut streams, "a", Some(30 * MINUTE));

        let four_minutes = Some(4 * MINUTE);
        assert!(streams.has(&id("a"), four_minutes));
        assert!(streams.place(&id("a"), four_minutes).initialized());

        // A track longer than the time left would break off before its end.
        let an_hour = Some(60 * MINUTE);
        assert!(!streams.has(&id("a"), an_hour));
        assert!(!streams.place(&id("a"), an_hour).initialized());
        // And asking replaced it: the old stream is gone for good.
        assert!(!streams.has(&id("a"), four_minutes));
    }

    #[test]
    fn a_track_of_unknown_length_needs_two_hours_and_a_margin() {
        // What does not say its length is as a rule a podcast episode.
        let mut streams = Streams::default();
        filled(&mut streams, "short", Some(120 * MINUTE));
        filled(&mut streams, "long", Some(122 * MINUTE));
        assert!(!streams.has(&id("short"), None));
        assert!(streams.has(&id("long"), None));
    }

    #[test]
    fn a_track_longer_than_any_stream_lasts_takes_what_a_fresh_one_gives() {
        let mut streams = Streams::default();
        filled(&mut streams, "fresh", Some(5 * 60 * MINUTE));
        filled(&mut streams, "old", Some(3 * 60 * MINUTE));
        let ten_hours = Some(10 * 60 * MINUTE);
        // Asking again would get no more than this, so it is kept.
        assert!(streams.has(&id("fresh"), ten_hours));
        assert!(!streams.has(&id("old"), ten_hours));
        // A length that is nonsense is no reason to panic.
        assert!(streams.has(&id("fresh"), Some(Duration::MAX)));
    }

    #[test]
    fn a_stream_with_no_expiry_is_kept() {
        let mut streams = Streams::default();
        filled(&mut streams, "a", None);
        assert!(streams.has(&id("a"), Some(60 * MINUTE)));
    }

    #[test]
    fn a_place_being_filled_is_shared() {
        let mut streams = Streams::default();
        let first = streams.place(&id("a"), None);
        let second = streams.place(&id("a"), None);
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!streams.has(&id("a"), None), "nothing was found yet");
    }

    #[test]
    fn the_least_recently_wanted_goes_first() {
        let mut streams = Streams::default();
        for n in 0..CAPACITY {
            filled(&mut streams, &format!("t{n}"), None);
        }
        // Wanting the oldest again makes it the newest.
        let _ = streams.place(&id("t0"), None);
        filled(&mut streams, "one-more", None);

        assert!(streams.has(&id("t0"), None));
        assert!(!streams.has(&id("t1"), None));
        assert!(streams.has(&id("one-more"), None));
    }

    #[test]
    fn a_forgotten_stream_is_looked_for_again() {
        let mut streams = Streams::default();
        filled(&mut streams, "a", None);
        streams.forget(&id("a"));
        assert!(!streams.place(&id("a"), None).initialized());
    }
}
