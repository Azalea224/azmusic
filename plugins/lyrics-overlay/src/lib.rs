// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics overlay: looks the playing track up on LRCLIB and shows its
//! lyrics over the page, with the line being sung picked out.
//!
//! A switch in the player bar shows and hides the overlay. While it is
//! hidden nothing is asked of LRCLIB, so the service only hears about the
//! tracks whose lyrics were wanted. A track is asked about once, when it
//! has started (not while it is being fetched, so skipping through a
//! queue asks nothing), and the answer is kept until azmusic closes,
//! "nothing found" included.

mod lrc;
mod lrclib;

use azmusic_plugin_sdk::{PlayerState, PlayerStatus, Plugin, debug, export, http, player, storage};
use azmusic_plugin_sdk::{ui, warn};

use lrclib::{Lyrics, Wanted};

/// LRCLIB asks clients to say who they are.
const CLIENT: &str = concat!(
    "azmusic-lyrics-overlay/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/Azalea224/azmusic)"
);
const ATTRIBUTION: &str = "Lyrics from LRCLIB";
/// How many tracks' answers are kept.
const KEPT: usize = 64;
/// How far ahead of the last position heard a line counts as being sung.
/// The position arrives twice a second with nothing in between, so a line
/// shown as it is reached would be up to half a second late; shown this
/// much early, it is never more than a quarter of a second out.
const LEAD_MS: u64 = 250;

/// What asking about a track came to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Found(Lyrics),
    /// LRCLIB has nothing for the track.
    Nothing,
    /// LRCLIB could not be asked. Not asked again unless the user says so.
    Failed,
}

/// What the overlay shows, so that a position report that changes nothing
/// draws nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Drawn {
    /// The overlay is empty.
    Nothing,
    /// A track's answer, with this line picked out.
    Track(String, Option<usize>),
}

#[derive(Default)]
struct LyricsOverlay {
    /// Whether the user wants the overlay. Kept in storage.
    visible: bool,
    /// The current track's id and what to ask about it.
    track: Option<(String, Wanted)>,
    /// Whether the current track has started: playing or paused, and not
    /// still being fetched.
    started: bool,
    position_ms: u64,
    /// Answers by track id, oldest first.
    answers: Vec<(String, Answer)>,
    drawn: Option<Drawn>,
}

impl Plugin for LyricsOverlay {
    fn start(&mut self) {
        self.visible = storage::get_flag("visible", false);
        self.render_switch();
        self.player_changed(&player::state());
    }

    fn player_changed(&mut self, state: &PlayerState) {
        self.track = state.track.as_ref().map(|track| {
            let wanted = Wanted {
                title: track.title.clone(),
                artist: track.artists.first().map(|artist| artist.name.clone()),
                album: track.album.clone(),
                duration_s: track
                    .duration_ms
                    .or(state.duration_ms)
                    .map(|ms| (ms + 500) / 1000),
            };
            (track.id.clone(), wanted)
        });
        self.started = matches!(state.status, PlayerStatus::Playing | PlayerStatus::Paused);
        self.position_ms = state.position_ms;
        self.show();
    }

    fn position(&mut self, position_ms: u64) {
        self.position_ms = position_ms;
        self.show();
    }

    fn action(&mut self, id: &str, value: Option<&str>) {
        match id {
            "visible" => {
                self.visible = value == Some("true");
                storage::set_flag("visible", self.visible);
                self.render_switch();
                self.show();
            }
            "retry" => {
                self.answers.retain(|(_, answer)| *answer != Answer::Failed);
                self.drawn = None;
                self.show();
            }
            _ => {}
        }
    }
}

impl LyricsOverlay {
    fn render_switch(&self) {
        let switch = ui::toggle("visible", "Lyrics", self.visible);
        ui::render(ui::Slot::PlayerBar, vec![switch]);
    }

    /// Brings the overlay up to date, asking LRCLIB if the current track
    /// has started and has not been asked about.
    fn show(&mut self) {
        let Some((id, wanted)) = self.track.clone().filter(|_| self.visible) else {
            self.draw(Drawn::Nothing, Vec::new());
            return;
        };
        if self.answer(&id).is_none() {
            if !self.started {
                self.draw(Drawn::Nothing, Vec::new());
                return;
            }
            // Asking takes a moment and nothing else happens meanwhile.
            self.draw(
                Drawn::Track(id.clone(), None),
                vec![ui::text("Looking for lyrics…")],
            );
            self.drawn = None;
            let answer = ask(&wanted);
            if self.answers.len() >= KEPT {
                self.answers.remove(0);
            }
            self.answers.push((id.clone(), answer));
        }
        let Some(answer) = self.answer(&id) else {
            return;
        };
        let line = match answer {
            Answer::Found(Lyrics::Synced(lines)) => {
                lrc::line_at(lines, self.position_ms.saturating_add(LEAD_MS))
            }
            _ => None,
        };
        // Position reports arrive twice a second and most change nothing:
        // stop before building the list again.
        if self.drawn == Some(Drawn::Track(id.clone(), line)) {
            return;
        }
        let widgets = match answer {
            Answer::Found(Lyrics::Synced(lines)) => {
                let items = lines.iter().map(|line| shown(&line.text)).collect();
                vec![ui::lines(items, line), ui::text(ATTRIBUTION)]
            }
            Answer::Found(Lyrics::Plain(lines)) => {
                vec![ui::lines(lines.clone(), None), ui::text(ATTRIBUTION)]
            }
            Answer::Found(Lyrics::Instrumental) => {
                vec![ui::text("This track has no words"), ui::text(ATTRIBUTION)]
            }
            Answer::Nothing => vec![ui::text("No lyrics on LRCLIB for this track")],
            Answer::Failed => vec![
                ui::text("LRCLIB could not be reached"),
                ui::button("retry", "Try again"),
            ],
        };
        self.draw(Drawn::Track(id, line), widgets);
    }

    fn answer(&self, id: &str) -> Option<&Answer> {
        let (_, answer) = self.answers.iter().find(|(kept, _)| kept == id)?;
        Some(answer)
    }

    /// Renders the overlay unless it already shows this.
    fn draw(&mut self, what: Drawn, widgets: Vec<ui::Widget>) {
        if self.drawn.as_ref() != Some(&what) {
            ui::render(ui::Slot::Overlay, widgets);
            self.drawn = Some(what);
        }
    }
}

/// A line as shown: a pause in the singing gets a note instead of a gap.
fn shown(text: &str) -> String {
    if text.is_empty() {
        "♪".to_owned()
    } else {
        text.to_owned()
    }
}

/// Asks LRCLIB about a track: first for the one record that matches it,
/// then, if there is none, for a list of likely ones. Two requests at most.
fn ask(wanted: &Wanted) -> Answer {
    let headers = [("User-Agent", CLIENT), ("Lrclib-Client", CLIENT)];
    if let Some(url) = lrclib::get_url(wanted) {
        match http::get_text(&url, &headers) {
            Ok(json) => {
                if let Some(lyrics) = lrclib::read_record(&json) {
                    return Answer::Found(lyrics);
                }
            }
            Err(http::Error::Status(404)) => debug!("no exact match, searching"),
            Err(error) => {
                warn!("LRCLIB did not answer: {error}");
                return Answer::Failed;
            }
        }
    }
    match http::get_text(&lrclib::search_url(wanted), &headers) {
        Ok(json) => match lrclib::read_search(&json, wanted.duration_s) {
            Some(lyrics) => Answer::Found(lyrics),
            None => Answer::Nothing,
        },
        Err(error) => {
            warn!("LRCLIB did not answer the search: {error}");
            Answer::Failed
        }
    }
}

export!(LyricsOverlay);
