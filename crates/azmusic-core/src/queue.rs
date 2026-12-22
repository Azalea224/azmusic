// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The play queue.

use azmusic_model::Track;
use serde::{Deserialize, Serialize};

/// What happens when the queue reaches its end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    /// Stop after the last track.
    #[default]
    Off,
    /// Start again from the first track.
    All,
    /// Repeat the current track.
    One,
}

/// An ordered list of tracks with a cursor on the one that is playing.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    tracks: Vec<Track>,
    current: Option<usize>,
    repeat: RepeatMode,
}

impl Queue {
    /// An empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the queue and puts the cursor on `start`. An out-of-range
    /// `start` is clamped to the last track.
    pub fn replace(&mut self, tracks: Vec<Track>, start: usize) {
        self.current = if tracks.is_empty() {
            None
        } else {
            Some(start.min(tracks.len() - 1))
        };
        self.tracks = tracks;
    }

    /// Adds tracks at the end.
    pub fn append(&mut self, tracks: impl IntoIterator<Item = Track>) {
        self.tracks.extend(tracks);
    }

    /// Inserts a track right after the current one, or first when nothing is
    /// current.
    pub fn play_next(&mut self, track: Track) {
        let at = self.current.map_or(0, |i| i + 1);
        self.tracks.insert(at, track);
    }

    /// Removes the track at `index`. Returns it, or `None` when out of range.
    /// The cursor keeps pointing at the same track where possible; removing
    /// the current track moves the cursor to the one that slid into its
    /// place.
    pub fn remove(&mut self, index: usize) -> Option<Track> {
        if index >= self.tracks.len() {
            return None;
        }
        let removed = self.tracks.remove(index);
        self.current = match self.current {
            Some(_) if self.tracks.is_empty() => None,
            Some(cur) if index < cur => Some(cur - 1),
            Some(cur) => Some(cur.min(self.tracks.len() - 1)),
            None => None,
        };
        Some(removed)
    }

    /// Empties the queue.
    pub fn clear(&mut self) {
        self.tracks.clear();
        self.current = None;
    }

    /// The track under the cursor.
    pub fn current(&self) -> Option<&Track> {
        self.current.and_then(|i| self.tracks.get(i))
    }

    /// The cursor position.
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// All tracks in order.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Number of tracks.
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether the queue has no tracks.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The repeat mode.
    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    /// Changes the repeat mode.
    pub fn set_repeat(&mut self, repeat: RepeatMode) {
        self.repeat = repeat;
    }

    /// Moves the cursor to `index` and returns that track.
    pub fn jump(&mut self, index: usize) -> Option<&Track> {
        if index < self.tracks.len() {
            self.current = Some(index);
        }
        self.tracks.get(index)
    }

    /// Advances to the track that should play when the current one ends by
    /// itself. Honours every repeat mode. Returns `None` at the end of the
    /// queue, leaving the cursor where it was.
    pub fn advance(&mut self) -> Option<&Track> {
        if self.repeat == RepeatMode::One {
            return self.current();
        }
        self.skip_next()
    }

    /// Moves to the next track because the user asked. Unlike
    /// [`Queue::advance`], repeat-one does not hold the cursor in place.
    pub fn skip_next(&mut self) -> Option<&Track> {
        let next = self.next_index()?;
        self.current = Some(next);
        self.tracks.get(next)
    }

    /// The track [`Queue::skip_next`] would move to, without moving.
    pub fn upcoming(&self) -> Option<&Track> {
        self.tracks.get(self.next_index()?)
    }

    fn next_index(&self) -> Option<usize> {
        let cur = self.current?;
        if cur + 1 < self.tracks.len() {
            Some(cur + 1)
        } else if self.repeat == RepeatMode::All {
            Some(0)
        } else {
            None
        }
    }

    /// Moves to the previous track. At the first track it wraps only when
    /// repeating the whole queue.
    pub fn skip_previous(&mut self) -> Option<&Track> {
        let cur = self.current?;
        let previous = if cur > 0 {
            cur - 1
        } else if self.repeat == RepeatMode::All {
            self.tracks.len() - 1
        } else {
            return None;
        };
        self.current = Some(previous);
        self.tracks.get(previous)
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{Artwork, LikeStatus, TrackId};

    use super::*;

    fn track(raw: &str) -> Track {
        Track {
            id: format!("fake:{raw}").parse::<TrackId>().expect("valid id"),
            title: raw.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        }
    }

    fn queue(names: &[&str], start: usize) -> Queue {
        let mut q = Queue::new();
        q.replace(names.iter().map(|n| track(n)).collect(), start);
        q
    }

    fn title(track: Option<&Track>) -> Option<&str> {
        track.map(|t| t.title.as_str())
    }

    #[test]
    fn walks_forward_and_stops_at_the_end() {
        let mut q = queue(&["a", "b", "c"], 0);
        assert_eq!(title(q.current()), Some("a"));
        assert_eq!(title(q.advance()), Some("b"));
        assert_eq!(title(q.advance()), Some("c"));
        assert_eq!(title(q.advance()), None);
        assert_eq!(
            title(q.current()),
            Some("c"),
            "cursor stays on the last track"
        );
    }

    #[test]
    fn repeat_all_wraps_both_ways() {
        let mut q = queue(&["a", "b"], 1);
        q.set_repeat(RepeatMode::All);
        assert_eq!(title(q.advance()), Some("a"));
        assert_eq!(title(q.skip_previous()), Some("b"));
    }

    #[test]
    fn repeat_one_holds_on_natural_end_but_not_on_skip() {
        let mut q = queue(&["a", "b"], 0);
        q.set_repeat(RepeatMode::One);
        assert_eq!(title(q.advance()), Some("a"));
        assert_eq!(title(q.skip_next()), Some("b"));
    }

    #[test]
    fn play_next_inserts_after_the_cursor() {
        let mut q = queue(&["a", "c"], 0);
        q.play_next(track("b"));
        let order: Vec<_> = q.tracks().iter().map(|t| t.title.as_str()).collect();
        assert_eq!(order, ["a", "b", "c"]);
        assert_eq!(q.current_index(), Some(0));
    }

    #[test]
    fn removing_keeps_the_cursor_on_the_same_track() {
        let mut q = queue(&["a", "b", "c"], 2);
        q.remove(0);
        assert_eq!(title(q.current()), Some("c"));
        q.remove(1);
        assert_eq!(
            title(q.current()),
            Some("b"),
            "cursor moves back when the last is removed"
        );
        q.remove(0);
        assert_eq!(q.current_index(), None);
        assert!(q.remove(5).is_none());
    }

    #[test]
    fn replace_clamps_the_start_index() {
        let q = queue(&["a", "b"], 9);
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(queue(&[], 0).current_index(), None);
    }
}
