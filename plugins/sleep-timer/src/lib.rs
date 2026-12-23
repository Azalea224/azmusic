// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sleep timer: pauses playback after a chosen time, or when the song
//! that is playing ends.
//!
//! A plugin cannot wait, so the timer is a moment to compare the clock
//! against whenever azmusic calls: about twice a second while music plays
//! (`position`), and on every change of the player. The time is measured
//! on the clock, not in music played: a timer set for 30 minutes ends 30
//! minutes later however long playback was paused in between. If it ends
//! while playback is paused there is nothing to pause, and the timer is
//! simply over: pressing play afterwards plays.
//!
//! "End of this song" pauses when the player moves on to another track, so
//! the next track is left paused at its start. A song set to repeat never
//! moves on, and so never ends the timer.

mod timer;

use std::time::{Duration, Instant};

use azmusic_plugin_sdk::{PlayerState, PlayerStatus, Plugin, export, info, player, ui};

use timer::{Timer, View};

/// The times offered, in minutes.
const CHOICES: [u64; 4] = [15, 30, 45, 60];
/// What "Add 5 minutes" adds.
const EXTRA: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct SleepTimer {
    timer: Timer,
    /// What is on screen, so a tick that changes nothing draws nothing.
    drawn: Option<View>,
}

impl Plugin for SleepTimer {
    fn start(&mut self) {
        self.timer.observe(&seen(&player::state()), Instant::now());
        self.render();
    }

    fn player_changed(&mut self, state: &PlayerState) {
        let pause = self.timer.observe(&seen(state), Instant::now());
        self.finish(pause);
    }

    fn position(&mut self, _position_ms: u64) {
        let pause = self.timer.tick(Instant::now());
        self.finish(pause);
    }

    fn action(&mut self, id: &str, value: Option<&str>) {
        let now = Instant::now();
        match (id, value) {
            ("end-of-track", _) => {
                if !self.timer.arm_for_this_track() {
                    info!("nothing is playing, so there is no song to wait for");
                }
            }
            ("extend", _) => self.timer.extend(EXTRA),
            // The switch in the player bar is only there while the timer
            // runs; switching it off cancels.
            ("cancel", _) | ("armed", Some("false")) => self.timer.cancel(),
            (id, _) => {
                let minutes = id.strip_prefix("minutes-").and_then(|n| n.parse().ok());
                if let Some(minutes) = minutes.filter(|minutes| CHOICES.contains(minutes)) {
                    self.timer.arm(now + Duration::from_secs(minutes * 60));
                }
            }
        }
        self.render();
    }
}

impl SleepTimer {
    /// Pauses if the timer just ran out, and shows where the timer stands.
    fn finish(&mut self, pause: bool) {
        if pause {
            info!("time is up, pausing");
            player::pause();
        }
        self.render();
    }

    /// Draws the sidebar panel and the player-bar switch, if what they
    /// show has changed.
    fn render(&mut self) {
        let view = self.timer.view(Instant::now());
        if self.drawn.as_ref() == Some(&view) {
            return;
        }
        let mut panel = vec![ui::text("Sleep timer")];
        let bar = match &view {
            View::Off => {
                for minutes in CHOICES {
                    let label = match minutes {
                        60 => "1 hour".to_owned(),
                        _ => format!("{minutes} minutes"),
                    };
                    panel.push(ui::button(format!("minutes-{minutes}"), label));
                }
                panel.push(ui::button("end-of-track", "End of this song"));
                Vec::new()
            }
            View::Counting(left) => {
                panel.push(ui::text(format!("Pauses in {left}")));
                panel.push(ui::button("extend", "Add 5 minutes"));
                panel.push(ui::button("cancel", "Cancel"));
                vec![ui::toggle("armed", format!("Sleep in {left}"), true)]
            }
            View::EndOfTrack => {
                panel.push(ui::text("Pauses after this song"));
                panel.push(ui::button("cancel", "Cancel"));
                vec![ui::toggle("armed", "Sleep after this song", true)]
            }
        };
        ui::render(ui::Slot::Sidebar, panel);
        ui::render(ui::Slot::PlayerBar, bar);
        self.drawn = Some(view);
    }
}

/// The two things the timer needs to know about the player.
fn seen(state: &PlayerState) -> timer::Seen {
    timer::Seen {
        track: state.track.as_ref().map(|track| track.id.clone()),
        status: match state.status {
            PlayerStatus::Playing => timer::Status::Playing,
            PlayerStatus::Loading => timer::Status::Loading,
            PlayerStatus::Paused | PlayerStatus::Stopped => timer::Status::Idle,
        },
    }
}

export!(SleepTimer);
