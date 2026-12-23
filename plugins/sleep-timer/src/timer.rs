// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The timer itself: what is armed, and when it says to pause. It calls
//! nothing in azmusic, so it can be tested anywhere.

use std::time::{Duration, Instant};

/// What the player was doing when last heard from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Status {
    /// Music is playing.
    Playing,
    /// A track is being fetched and will play.
    Loading,
    /// Paused or stopped.
    #[default]
    Idle,
}

/// What a change of the player says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Seen {
    /// The id of the current track.
    pub(crate) track: Option<String>,
    pub(crate) status: Status,
}

/// What is armed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Armed {
    #[default]
    Nothing,
    /// Pause at this moment.
    At(Instant),
    /// Pause when the player leaves this track.
    AfterTrack(String),
    /// The track has been left; pause as soon as the next one plays.
    AtNextPlay,
}

/// What to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum View {
    /// Nothing is armed.
    Off,
    /// Counting down, with the time left as text.
    Counting(String),
    /// Waiting for the song to end.
    EndOfTrack,
}

/// The sleep timer.
#[derive(Debug, Default)]
pub(crate) struct Timer {
    armed: Armed,
    /// The player as last heard from.
    seen: Seen,
}

impl Timer {
    /// Arms the timer to pause at `deadline`, replacing what was armed.
    pub(crate) fn arm(&mut self, deadline: Instant) {
        self.armed = Armed::At(deadline);
    }

    /// Arms the timer to pause when the current track is left. Says
    /// whether there is a current track to wait for.
    pub(crate) fn arm_for_this_track(&mut self) -> bool {
        match &self.seen.track {
            Some(track) => {
                self.armed = Armed::AfterTrack(track.clone());
                true
            }
            None => false,
        }
    }

    /// Moves a counting timer's end later.
    pub(crate) fn extend(&mut self, by: Duration) {
        if let Armed::At(deadline) = &mut self.armed {
            *deadline += by;
        }
    }

    /// Disarms the timer.
    pub(crate) fn cancel(&mut self) {
        self.armed = Armed::Nothing;
    }

    /// Takes in a position report, which arrives about twice a second while
    /// music plays and after a seek. Says whether to pause now.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        self.run_out(now)
    }

    /// Takes in a change of the player. Says whether to pause now.
    pub(crate) fn observe(&mut self, seen: &Seen, now: Instant) -> bool {
        // Judged against the player as it was before this change: a timer
        // that ran out while paused must not pause the play that follows.
        let mut pause = self.run_out(now);

        if matches!(&self.armed, Armed::AfterTrack(track) if seen.track.as_ref() != Some(track)) {
            self.armed = Armed::AtNextPlay;
        }
        if self.armed == Armed::AtNextPlay {
            match (seen.status, &seen.track) {
                // The next track is still being fetched and would start by
                // itself: keep waiting for it.
                (Status::Loading, Some(_)) => {}
                (Status::Playing, Some(_)) => {
                    self.armed = Armed::Nothing;
                    pause = true;
                }
                // The next track is there and not playing. Pausing again
                // costs nothing, and holds if the player was about to go on.
                (Status::Idle, Some(_)) => {
                    self.armed = Armed::Nothing;
                    pause = true;
                }
                // The queue ended: nothing left to do.
                (_, None) => self.armed = Armed::Nothing,
            }
        }

        self.seen = seen.clone();
        pause
    }

    /// Ends a counting timer whose time has come. Says whether there is
    /// music to pause.
    fn run_out(&mut self, now: Instant) -> bool {
        match self.armed {
            Armed::At(deadline) if now >= deadline => {
                self.armed = Armed::Nothing;
                self.seen.status != Status::Idle
            }
            _ => false,
        }
    }

    /// What to show at `now`.
    pub(crate) fn view(&self, now: Instant) -> View {
        match &self.armed {
            Armed::Nothing => View::Off,
            Armed::At(deadline) => {
                View::Counting(time_left(deadline.saturating_duration_since(now)))
            }
            Armed::AfterTrack(_) | Armed::AtNextPlay => View::EndOfTrack,
        }
    }
}

/// A time left as short text: whole minutes, rounded up, down to the last
/// minute, then seconds.
fn time_left(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    if seconds > 60 {
        format!("{} min", seconds.div_ceil(60))
    } else {
        format!("{seconds} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    fn seen(track: Option<&str>, status: Status) -> Seen {
        Seen {
            track: track.map(str::to_owned),
            status,
        }
    }

    /// A timer that has heard track `a` playing.
    fn playing(now: Instant) -> Timer {
        let mut timer = Timer::default();
        assert!(!timer.observe(&seen(Some("a"), Status::Playing), now));
        timer
    }

    #[test]
    fn pauses_at_the_first_tick_after_the_deadline() {
        let start = Instant::now();
        let mut timer = playing(start);
        timer.arm(start + 15 * MINUTE);
        assert!(!timer.tick(start + 14 * MINUTE));
        assert_eq!(
            timer.view(start + 14 * MINUTE),
            View::Counting("60 s".to_owned())
        );
        assert!(timer.tick(start + 15 * MINUTE));
        assert_eq!(timer.view(start + 15 * MINUTE), View::Off);
        assert!(!timer.tick(start + 16 * MINUTE), "it pauses once");
    }

    #[test]
    fn a_change_of_the_player_after_the_deadline_pauses_too() {
        let start = Instant::now();
        let mut timer = playing(start);
        timer.arm(start + MINUTE);
        // The next song starting, before any position report.
        assert!(timer.observe(&seen(Some("b"), Status::Loading), start + 2 * MINUTE));
    }

    #[test]
    fn paused_time_counts_and_a_timer_that_ends_while_paused_just_ends() {
        let start = Instant::now();
        let mut timer = playing(start);
        timer.arm(start + 30 * MINUTE);
        assert!(!timer.observe(&seen(Some("a"), Status::Idle), start + 10 * MINUTE));
        // Play is pressed an hour later: the timer is over and nothing is
        // paused.
        assert!(!timer.observe(&seen(Some("a"), Status::Playing), start + 70 * MINUTE));
        assert_eq!(timer.view(start + 70 * MINUTE), View::Off);
        assert!(!timer.tick(start + 71 * MINUTE));
    }

    #[test]
    fn extending_and_cancelling() {
        let start = Instant::now();
        let mut timer = playing(start);
        timer.arm(start + 15 * MINUTE);
        timer.extend(5 * MINUTE);
        assert!(!timer.tick(start + 16 * MINUTE));
        assert_eq!(
            timer.view(start + 16 * MINUTE),
            View::Counting("4 min".to_owned())
        );
        timer.cancel();
        assert!(!timer.tick(start + 30 * MINUTE));
        timer.extend(5 * MINUTE);
        assert_eq!(timer.view(start), View::Off, "nothing to extend");
    }

    #[test]
    fn end_of_track_pauses_when_the_next_track_plays() {
        let start = Instant::now();
        let mut timer = playing(start);
        assert!(timer.arm_for_this_track());
        assert_eq!(timer.view(start), View::EndOfTrack);
        // Pausing, resuming and changing the volume do not end it.
        assert!(!timer.observe(&seen(Some("a"), Status::Idle), start));
        assert!(!timer.observe(&seen(Some("a"), Status::Playing), start));
        // The next track is fetched, then plays.
        assert!(!timer.observe(&seen(Some("b"), Status::Loading), start));
        assert_eq!(timer.view(start), View::EndOfTrack);
        assert!(timer.observe(&seen(Some("b"), Status::Playing), start));
        assert_eq!(timer.view(start), View::Off);
    }

    #[test]
    fn end_of_track_pauses_a_next_track_that_plays_at_once() {
        let start = Instant::now();
        let mut timer = playing(start);
        assert!(timer.arm_for_this_track());
        assert!(timer.observe(&seen(Some("b"), Status::Playing), start));
    }

    #[test]
    fn end_of_track_ends_quietly_when_the_queue_does() {
        let start = Instant::now();
        let mut timer = playing(start);
        assert!(timer.arm_for_this_track());
        assert!(!timer.observe(&seen(None, Status::Idle), start));
        assert_eq!(timer.view(start), View::Off);
    }

    #[test]
    fn end_of_track_needs_a_track() {
        let mut timer = Timer::default();
        assert!(!timer.arm_for_this_track());
        assert_eq!(timer.view(Instant::now()), View::Off);
    }

    #[test]
    fn time_left_is_short_text() {
        assert_eq!(time_left(15 * MINUTE), "15 min");
        assert_eq!(time_left(Duration::from_millis(14 * 60_000 + 1)), "15 min");
        assert_eq!(time_left(Duration::from_secs(61)), "2 min");
        assert_eq!(time_left(Duration::from_secs(60)), "60 s");
        assert_eq!(time_left(Duration::from_millis(1500)), "2 s");
        assert_eq!(time_left(Duration::ZERO), "0 s");
    }
}
