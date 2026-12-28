// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The play queue.

use std::sync::Arc;

use azmusic_model::{LikeStatus, Track, TrackId};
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
    /// Shared with whoever shows the queue, so that the copy a long one
    /// costs is made when the tracks change and not whenever they are read.
    tracks: Arc<Vec<Track>>,
    /// For each track, where it stood before the queue was shuffled.
    /// Only meaningful while `shuffled`; kept the same length as `tracks`.
    places: Vec<u64>,
    current: Option<usize>,
    repeat: RepeatMode,
    shuffled: bool,
    dice: Dice,
}

/// A small random number generator: enough to shuffle a queue, and not
/// worth a dependency.
#[derive(Debug, Clone)]
struct Dice(u64);

impl Default for Dice {
    fn default() -> Self {
        use std::hash::{BuildHasher, Hasher};
        // The standard library seeds each `RandomState` differently.
        let seed = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        Self(seed | 1)
    }
}

impl Dice {
    /// A number below `bound`, which must not be zero.
    fn below(&mut self, bound: usize) -> usize {
        // xorshift64*.
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let value = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33;
        usize::try_from(value).unwrap_or(0) % bound
    }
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
        self.tracks = Arc::new(tracks);
        self.number_places();
        if self.shuffled {
            self.shuffle_what_follows();
        }
    }

    /// Adds tracks at the end. They stay at the end when the queue is
    /// shuffled: what was just added is not mixed into what was there.
    pub fn append(&mut self, tracks: impl IntoIterator<Item = Track>) {
        let mut tracks = tracks.into_iter().peekable();
        // Nothing to add is no reason to copy a list that is shared.
        if tracks.peek().is_none() {
            return;
        }
        Arc::make_mut(&mut self.tracks).extend(tracks);
        let mut place = self.places.iter().copied().max().map_or(0, |last| last + 1);
        while self.places.len() < self.tracks.len() {
            self.places.push(place);
            place += 1;
        }
    }

    /// Inserts a track right after the current one, or first when nothing is
    /// current.
    pub fn play_next(&mut self, track: Track) {
        let at = self.current.map_or(0, |i| i + 1);
        Arc::make_mut(&mut self.tracks).insert(at, track);
        // Unshuffled, it stays behind the track it was put after.
        let place = self
            .current
            .and_then(|i| self.places.get(i).copied())
            .unwrap_or(0);
        self.places.insert(at, place);
    }

    /// Moves the track at `from` so that it ends up at `to`. Returns whether
    /// anything moved. The cursor stays on the track it was on.
    pub fn move_track(&mut self, from: usize, to: usize) -> bool {
        if from == to || from >= self.tracks.len() || to >= self.tracks.len() {
            return false;
        }
        let tracks = Arc::make_mut(&mut self.tracks);
        let track = tracks.remove(from);
        tracks.insert(to, track);
        let place = self.places.remove(from);
        self.places.insert(to, place);
        self.current = self.current.map(|cur| {
            if cur == from {
                to
            } else if from < cur && cur <= to {
                cur - 1
            } else if to <= cur && cur < from {
                cur + 1
            } else {
                cur
            }
        });
        true
    }

    /// Whether the queue is shuffled.
    pub fn shuffled(&self) -> bool {
        self.shuffled
    }

    /// Shuffles or unshuffles the queue.
    ///
    /// Shuffling leaves the current track and what came before it alone and
    /// mixes what follows. Unshuffling puts every track back where it stood,
    /// with the cursor still on the current one. While the queue is
    /// shuffled, a queue that replaces it is shuffled too.
    pub fn set_shuffled(&mut self, shuffled: bool) {
        if shuffled == self.shuffled {
            return;
        }
        self.shuffled = shuffled;
        if shuffled {
            self.number_places();
            self.shuffle_what_follows();
        } else {
            let current = self.current;
            let mut rows: Vec<(u64, bool, Track)> = std::mem::take(Arc::make_mut(&mut self.tracks))
                .into_iter()
                .zip(std::mem::take(&mut self.places))
                .enumerate()
                .map(|(index, (track, place))| (place, Some(index) == current, track))
                .collect();
            // Stable, so tracks added while shuffled keep their order.
            rows.sort_by_key(|(place, _, _)| *place);
            self.current = rows.iter().position(|(_, is_current, _)| *is_current);
            self.tracks = Arc::new(rows.into_iter().map(|(_, _, track)| track).collect());
            self.number_places();
        }
    }

    /// Makes the order the tracks are in now the one to go back to.
    fn number_places(&mut self) {
        self.places = (0..self.tracks.len() as u64).collect();
    }

    /// Mixes the tracks after the cursor (all of them when there is none).
    fn shuffle_what_follows(&mut self) {
        let first = self.current.map_or(0, |cur| cur + 1);
        // Fewer than two have no other order, and need no copy.
        if self.tracks.len() < first + 2 {
            return;
        }
        let tracks = Arc::make_mut(&mut self.tracks);
        // Fisher-Yates over the tail.
        for index in (first + 1..tracks.len()).rev() {
            let other = first + self.dice.below(index - first + 1);
            tracks.swap(index, other);
            self.places.swap(index, other);
        }
    }

    /// Removes the track at `index`. Returns it, or `None` when out of range.
    /// The cursor keeps pointing at the same track where possible; removing
    /// the current track moves the cursor to the one that slid into its
    /// place.
    pub fn remove(&mut self, index: usize) -> Option<Track> {
        if index >= self.tracks.len() {
            return None;
        }
        let removed = Arc::make_mut(&mut self.tracks).remove(index);
        self.places.remove(index);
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
        self.tracks = Arc::default();
        self.places.clear();
        self.current = None;
    }

    /// Records a rating on every copy of a track in the queue. Returns
    /// whether any copy changed.
    pub fn set_like(&mut self, track: &TrackId, like: LikeStatus) -> bool {
        let differs = |queued: &Track| &queued.id == track && queued.like != like;
        if !self.tracks.iter().any(differs) {
            return false;
        }
        for queued in Arc::make_mut(&mut self.tracks) {
            if differs(queued) {
                queued.like = like;
            }
        }
        true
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

    /// All tracks in order, to keep: the list itself and no copy of it.
    /// What is done to the queue afterwards does not show in it.
    pub fn shared_tracks(&self) -> Arc<Vec<Track>> {
        Arc::clone(&self.tracks)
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

    /// The track [`Queue::advance`] would move to, without moving: the
    /// one that plays when the current one ends by itself.
    pub fn following(&self) -> Option<&Track> {
        if self.repeat == RepeatMode::One {
            return self.current();
        }
        self.upcoming()
    }

    fn next_index(&self) -> Option<usize> {
        let Some(cur) = self.current else {
            // Tracks were added to an empty queue and none was played.
            return (!self.tracks.is_empty()).then_some(0);
        };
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

    fn titles_of(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|track| track.title.as_str()).collect()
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
    fn who_shows_the_queue_is_handed_the_list_and_not_a_copy() {
        let mut q = queue(&["a", "b", "c"], 0);
        let shown = q.shared_tracks();
        q.append([]);
        q.advance();
        // One song follows, and has no other place to go.
        q.set_shuffled(true);
        q.skip_next();
        q.set_repeat(RepeatMode::All);
        q.set_like(&track("nowhere").id, LikeStatus::Liked);
        q.set_like(&track("a").id, LikeStatus::Indifferent);
        assert!(
            Arc::ptr_eq(&shown, &q.shared_tracks()),
            "nothing changed the tracks"
        );
    }

    #[test]
    fn a_list_handed_out_stays_as_it_was() {
        let changes: [fn(&mut Queue); 8] = [
            |q| q.append([track("d")]),
            |q| q.play_next(track("d")),
            |q| assert!(q.move_track(0, 2)),
            |q| assert!(q.remove(1).is_some()),
            |q| q.clear(),
            |q| q.replace(vec![track("d")], 0),
            |q| assert!(q.set_like(&track("a").id, LikeStatus::Liked)),
            // Until the dice say another order than there was.
            |q| {
                while titles_of(q.tracks()) == ["a", "b", "c"] {
                    q.set_shuffled(false);
                    q.set_shuffled(true);
                }
            },
        ];
        for (number, change) in changes.into_iter().enumerate() {
            let mut q = queue(&["a", "b", "c"], 0);
            let shown = q.shared_tracks();
            change(&mut q);
            assert_eq!(titles_of(&shown), ["a", "b", "c"], "change {number}");
            assert_eq!(shown[0].like, LikeStatus::Indifferent, "change {number}");
            assert_ne!(*shown, *q.shared_tracks(), "change {number} did something");
        }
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

    fn titles(q: &Queue) -> Vec<&str> {
        q.tracks().iter().map(|t| t.title.as_str()).collect()
    }

    const TEN: [&str; 10] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];

    #[test]
    fn moving_a_track_keeps_the_cursor_on_what_is_playing() {
        let mut q = queue(&["a", "b", "c", "d"], 1);
        assert!(q.move_track(3, 0));
        assert_eq!(titles(&q), ["d", "a", "b", "c"]);
        assert_eq!(title(q.current()), Some("b"));

        assert!(q.move_track(0, 3));
        assert_eq!(titles(&q), ["a", "b", "c", "d"]);
        assert_eq!(title(q.current()), Some("b"));

        // Moving the current track takes the cursor with it.
        assert!(q.move_track(1, 2));
        assert_eq!(titles(&q), ["a", "c", "b", "d"]);
        assert_eq!(q.current_index(), Some(2));

        assert!(!q.move_track(1, 1));
        assert!(!q.move_track(0, 9));
        assert!(!q.move_track(9, 0));
    }

    #[test]
    fn shuffling_mixes_only_what_follows_the_current_track() {
        let mut q = queue(&TEN, 2);
        q.set_shuffled(true);
        assert!(q.shuffled());
        assert_eq!(&titles(&q)[..3], ["a", "b", "c"]);
        assert_eq!(title(q.current()), Some("c"));

        let mut tail = titles(&q)[3..].to_vec();
        tail.sort_unstable();
        assert_eq!(tail, &TEN[3..], "the same tracks, none lost or doubled");
    }

    #[test]
    fn shuffling_changes_the_order() {
        // Ten tracks can come out in the order they went in, but not
        // twenty times in a row.
        let moved = (0..20).any(|_| {
            let mut q = queue(&TEN, 0);
            q.set_shuffled(true);
            titles(&q) != TEN
        });
        assert!(moved);
    }

    #[test]
    fn unshuffling_puts_the_tracks_back_and_keeps_the_current_one() {
        let mut q = queue(&TEN, 0);
        q.set_shuffled(true);
        let playing = title(q.skip_next()).map(str::to_owned);
        let playing = title(q.skip_next()).map(str::to_owned).or(playing);

        q.set_shuffled(false);
        assert_eq!(titles(&q), TEN);
        assert_eq!(title(q.current()).map(str::to_owned), playing);
    }

    #[test]
    fn tracks_added_while_shuffled_find_a_place_when_unshuffled() {
        let mut q = queue(&TEN, 0);
        q.set_shuffled(true);
        q.play_next(track("next"));
        q.append([track("last")]);
        assert_eq!(titles(&q)[1], "next");
        assert_eq!(titles(&q)[11], "last");
        q.remove(5);

        q.set_shuffled(false);
        let order = titles(&q);
        assert_eq!(&order[..2], ["a", "next"], "behind the track it followed");
        assert_eq!(order[order.len() - 1], "last");
        assert_eq!(order.len(), 11);
    }

    #[test]
    fn a_queue_that_replaces_a_shuffled_one_is_shuffled_too() {
        let mut q = Queue::new();
        q.set_shuffled(true);
        let moved = (0..20).any(|_| {
            q.replace(TEN.iter().map(|n| track(n)).collect(), 0);
            assert_eq!(title(q.current()), Some("a"), "what was asked for plays");
            titles(&q) != TEN
        });
        assert!(moved);
        q.set_shuffled(false);
        assert_eq!(titles(&q), TEN);
    }

    /// The queue as a list of names, each of them once: what is asked of
    /// it is found by name, which leaves no position to get wrong.
    #[derive(Default)]
    struct Model {
        rows: Vec<String>,
        /// The same tracks as they stand once shuffle is off again. One
        /// put behind another to play next shares its place, and those
        /// that share one keep the order they are in.
        home: Vec<Vec<String>>,
        current: Option<String>,
    }

    impl Model {
        fn at(rows: &[String], name: Option<&String>) -> Option<usize> {
            rows.iter().position(|row| Some(row) == name)
        }

        fn go_home(&mut self) {
            let rows = std::mem::take(&mut self.rows);
            for place in &self.home {
                let shared = rows.iter().filter(|name| place.contains(name));
                self.rows.extend(shared.cloned());
            }
        }

        /// What was mixed is only right if it is the same tracks.
        fn take_mixed(&mut self, queue: &Queue) {
            let from = Self::at(&self.rows, self.current.as_ref()).map_or(0, |at| at + 1);
            let shown: Vec<String> = queue.tracks().iter().map(|t| t.title.clone()).collect();
            assert_eq!(shown[..from], self.rows[..from]);
            let (mut mixed, mut had) = (shown[from..].to_vec(), self.rows[from..].to_vec());
            mixed.sort();
            had.sort();
            assert_eq!(mixed, had);
            self.rows = shown;
        }
    }

    #[test]
    fn any_order_of_changes_leaves_what_a_plain_list_would() {
        let mut dice = Dice(1);
        for round in 1..300 {
            // Mixed alike each time, so that a failure can be seen again.
            let mut q = Queue {
                dice: Dice(round),
                ..Queue::new()
            };
            let (mut model, mut made) = (Model::default(), 0);
            for _ in 0..60 {
                let mut new = |count: usize| -> Vec<String> {
                    made += count;
                    (made - count..made).map(|n| n.to_string()).collect()
                };
                let (row, other) = (dice.below(q.len() + 1), dice.below(q.len() + 1));
                let at = Model::at(&model.rows, model.current.as_ref());
                match dice.below(12) {
                    0 => {
                        let names = new(dice.below(6));
                        let start = dice.below(7);
                        q.replace(names.iter().map(|n| track(n)).collect(), start);
                        model.current = names.get(start).or(names.last()).cloned();
                        model.home = names.iter().map(|n| vec![n.clone()]).collect();
                        model.rows = names;
                        if q.shuffled() {
                            model.take_mixed(&q);
                        }
                    }
                    1 | 2 => {
                        let names = new(dice.below(4));
                        q.append(names.iter().map(|n| track(n)));
                        model.rows.extend(names.clone());
                        model.home.extend(names.into_iter().map(|n| vec![n]));
                    }
                    3 | 4 => {
                        let name = new(1).remove(0);
                        q.play_next(track(&name));
                        model.rows.insert(at.map_or(0, |at| at + 1), name.clone());
                        // Behind the current one, or first of all.
                        let on = model.current.as_ref();
                        let place = model
                            .home
                            .iter()
                            .position(|place| on.is_some_and(|on| place.contains(on)));
                        if model.home.is_empty() {
                            model.home.push(Vec::new());
                        }
                        model.home[place.unwrap_or(0)].push(name);
                    }
                    5 | 6 => {
                        let removed = q.remove(row).map(|track| track.title);
                        assert_eq!(removed.as_ref(), model.rows.get(row));
                        if let Some(name) = removed {
                            model.rows.remove(row);
                            for place in &mut model.home {
                                place.retain(|other| *other != name);
                            }
                            if model.rows.is_empty() {
                                model.home.clear();
                            }
                            if model.current == Some(name) {
                                model.current = model.rows.get(row).or(model.rows.last()).cloned();
                            }
                        }
                    }
                    7 | 8 => {
                        let moves = row != other && row.max(other) < model.rows.len();
                        assert_eq!(q.move_track(row, other), moves);
                        if moves {
                            let name = model.rows.remove(row);
                            model.rows.insert(other, name);
                        }
                    }
                    9 => {
                        let shuffle = !q.shuffled();
                        q.set_shuffled(shuffle);
                        if shuffle {
                            model.home = model.rows.iter().map(|n| vec![n.clone()]).collect();
                            model.take_mixed(&q);
                        } else {
                            model.go_home();
                        }
                    }
                    10 => q.set_repeat(
                        [RepeatMode::Off, RepeatMode::All, RepeatMode::One][dice.below(3)],
                    ),
                    _ => {
                        let next = at.map_or(0, |at| at + 1);
                        let wraps = q.repeat() == RepeatMode::All;
                        let next = model
                            .rows
                            .get(next)
                            .or(model.rows.first().filter(|_| wraps));
                        let next = next.cloned();
                        assert_eq!(title(q.skip_next()), next.as_deref());
                        model.current = next.or(model.current);
                    }
                }
                assert_eq!(titles_of(q.tracks()), model.rows);
                assert_eq!(title(q.current()), model.current.as_deref());
                assert_eq!(q.places.len(), q.tracks.len());
            }
        }
    }
}
