// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics overlay: looks for the playing track's lyrics and shows them
//! on the Lyrics page, with the line being sung picked out when the lyrics
//! say when each line is sung.
//!
//! Three places are asked, in this order, until one has lyrics: NetEase
//! Cloud Music, which has the most songs with timed lines; LRCLIB; and the
//! music service the track is played from, whose lyrics mostly come
//! without times.
//!
//! **Nothing is asked of anybody until azmusic says that somebody is
//! looking.** Two switches in the player bar's slot say it. azmusic works
//! them and draws neither (`extensions.rs` in its interface has the other
//! side, and the two are to be changed together):
//!
//! - `visible` is what the user chose: to have the line being sung over
//!   the other pages. It is kept from one run to the next, under the name
//!   it had when it was a switch in the player bar that did all of this,
//!   and by itself it does nothing.
//! - `look` is whether lyrics are wanted now, because the Lyrics page is
//!   open or because of that choice. It is off at every start and kept
//!   nowhere, so a page that was open as azmusic quit, or was ended, asks
//!   nothing in the next run.
//!
//! So the sources only hear about the tracks whose lyrics were wanted. A
//! track is asked about once, when it has started (not while it is being
//! fetched, so skipping through a queue asks nothing), and the answer is
//! kept until azmusic closes, "nothing found" included.

mod lrc;
mod lrclib;
mod netease;

use std::time::{Duration, Instant};

use azmusic_plugin_sdk::lyrics::{self, LyricsError};
use azmusic_plugin_sdk::{PlayerState, PlayerStatus, Plugin, debug, export, http, player, storage};
use azmusic_plugin_sdk::{ui, warn};

use lrc::Line;

/// LRCLIB asks clients to say who they are.
const CLIENT: &str = concat!(
    "azmusic-lyrics-overlay/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/Azalea224/azmusic)"
);
/// The places lyrics come from, as they are named to the user.
const NETEASE: &str = "NetEase Cloud Music";
const LRCLIB: &str = "LRCLIB";
const SERVICE: &str = "the music service";
/// What is said of lyrics that come without times.
const UNTIMED: &str = "These lyrics are not timed";
/// The switch for the line over other pages. Its name is also what the
/// choice is stored under.
const OVER_PAGES: &str = "visible";
/// The switch for whether lyrics are wanted now.
const LOOK: &str = "look";
/// How many tracks' answers are kept.
const KEPT: usize = 64;
/// How far ahead of the last position heard a line counts as being sung.
/// The position arrives twice a second with nothing in between, so a line
/// shown as it is reached would be up to half a second late; shown this
/// much early, it is never more than a quarter of a second out.
const LEAD_MS: u64 = 250;
/// How long may have gone by for another place still to be asked. A
/// request is given up after ten seconds and a place is asked twice at
/// most, so looking for one track's lyrics ends within forty seconds
/// whatever happens, and azmusic switches off a plugin that keeps it
/// waiting for sixty.
const PATIENCE: Duration = Duration::from_secs(20);

/// The track to find lyrics for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) title: String,
    /// Everybody the track is credited to, the first named first.
    pub(crate) artists: Vec<String>,
    pub(crate) album: Option<String>,
    pub(crate) duration_s: Option<u64>,
}

impl Wanted {
    /// The first artist, if the track names one.
    pub(crate) fn artist(&self) -> Option<&str> {
        self.artists.first().map(String::as_str)
    }
}

/// Lyrics for a track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lyrics {
    /// Lines with the time each is sung at.
    Synced(Vec<Line>),
    /// Lines without times.
    Plain(Vec<String>),
    /// The track is known to have no words.
    Instrumental,
}

/// What asking about a track came to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// Lyrics, and the line that says where they come from.
    Found(Lyrics, String),
    /// Every place was asked and none has anything for the track.
    Nothing,
    /// Nothing was found, and these places could not be asked. Not asked
    /// again unless the user says so.
    Unreached(Vec<&'static str>),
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
    /// Whether the user chose the line over other pages. Kept in storage
    /// for azmusic, which says what follows from it.
    over_pages: bool,
    /// Whether azmusic wants lyrics now. Never stored: see the top.
    look: bool,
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
        self.over_pages = storage::get_flag(OVER_PAGES, false);
        self.render_switches();
        self.player_changed(&player::state());
    }

    fn player_changed(&mut self, state: &PlayerState) {
        self.track = state.track.as_ref().map(|track| {
            let wanted = Wanted {
                title: track.title.clone(),
                artists: track.artists.iter().map(|a| a.name.clone()).collect(),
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
            OVER_PAGES => {
                self.over_pages = value == Some("true");
                storage::set_flag(OVER_PAGES, self.over_pages);
                self.render_switches();
            }
            LOOK => {
                self.look = value == Some("true");
                self.render_switches();
                self.show();
            }
            "retry" => {
                self.answers
                    .retain(|(_, answer)| !matches!(answer, Answer::Unreached(_)));
                self.drawn = None;
                self.show();
            }
            _ => {}
        }
    }
}

impl LyricsOverlay {
    /// Says how the two switches stand. The words are for an azmusic that
    /// would draw them.
    fn render_switches(&self) {
        let switches = vec![
            ui::toggle(OVER_PAGES, "Lyrics over other pages", self.over_pages),
            ui::toggle(LOOK, "Look for lyrics", self.look),
        ];
        ui::render(ui::Slot::PlayerBar, switches);
    }

    /// Brings the overlay up to date, looking for the current track's
    /// lyrics if they are wanted, it has started and it has not been asked
    /// about.
    fn show(&mut self) {
        let Some((id, wanted)) = self.track.clone().filter(|_| self.look) else {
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
            let Some(answer) = ask(&id, &wanted) else {
                // The player has moved on meanwhile, and says so next.
                return;
            };
            if self.answers.len() >= KEPT {
                self.answers.remove(0);
            }
            self.answers.push((id.clone(), answer));
        }
        let Some(answer) = self.answer(&id) else {
            return;
        };
        let line = match answer {
            Answer::Found(Lyrics::Synced(lines), _) => {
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
            Answer::Found(Lyrics::Synced(lines), source) => {
                let items = lines
                    .iter()
                    .map(|line| (line.at_ms, shown(&line.text)))
                    .collect();
                vec![ui::timed_lines(items, line), ui::text(source)]
            }
            // Nothing says when these are sung, so nothing is picked out
            // and the listener scrolls.
            Answer::Found(Lyrics::Plain(lines), source) => vec![
                ui::lines(lines.clone(), None),
                // Said first, so that it is what floats over a page where
                // no line can: there is no line to follow, only a page to
                // read.
                ui::text(UNTIMED),
                ui::text(source),
            ],
            Answer::Found(Lyrics::Instrumental, source) => {
                vec![ui::text("This track has no words"), ui::text(source)]
            }
            Answer::Nothing => vec![ui::text("No lyrics found for this track")],
            Answer::Unreached(places) => vec![
                ui::text(format!(
                    "No lyrics found. {} could not be reached.",
                    listed(places)
                )),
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

/// Names as a sentence opens with them: "A", "A and B", "A, B and C".
fn listed(names: &[&str]) -> String {
    let text = match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    };
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => text,
    }
}

/// The line under lyrics that says where they come from.
fn from(place: &str) -> String {
    format!("Lyrics from {place}")
}

/// A place that could not be asked, or did not answer as it should.
struct Unreached;

/// Looks for a track's lyrics: at NetEase, then at LRCLIB, then in what
/// the music service itself has. The first to have any is the answer.
/// `None` if the track stopped being the loaded one meanwhile, when there
/// is nothing worth keeping.
///
/// A place that cannot be reached is passed over. The service's own
/// lyrics come last because asking for them is a request to the service,
/// which is better left alone when somebody else has the words, and
/// because they mostly come without times.
fn ask(id: &str, wanted: &Wanted) -> Option<Answer> {
    // The log can then show that nothing was asked when nobody was looking.
    debug!("looking for a song's lyrics");
    let began = Instant::now();
    // The song that plays by then waits for this to end, and nobody reads
    // the words of the one before.
    let left = || player::state().track.is_none_or(|track| track.id != id);
    let mut unreached = Vec::new();

    match ask_netease(wanted) {
        Ok(Some(lyrics)) => return Some(Answer::Found(lyrics, from(NETEASE))),
        Ok(None) => {}
        Err(Unreached) => unreached.push(NETEASE),
    }
    if left() {
        return None;
    }

    if began.elapsed() > PATIENCE {
        unreached.push(LRCLIB);
    } else {
        match ask_lrclib(wanted) {
            Ok(Some(lyrics)) => return Some(Answer::Found(lyrics, from(LRCLIB))),
            Ok(None) => {}
            Err(Unreached) => unreached.push(LRCLIB),
        }
    }
    if left() {
        return None;
    }

    if began.elapsed() > PATIENCE {
        unreached.push(SERVICE);
    } else {
        match lyrics::service(id) {
            Ok(Some(found)) => {
                if let Some(lyrics) = of_service(&found) {
                    // The service's own line about the source is shown
                    // as it gave it.
                    return Some(Answer::Found(lyrics, found.source));
                }
            }
            Ok(None) => {}
            Err(lyrics::Error(LyricsError::NotCurrent)) => return None,
            Err(error) => {
                warn!("the music service gave no lyrics: {error}");
                unreached.push(SERVICE);
            }
        }
    }

    Some(if unreached.is_empty() {
        Answer::Nothing
    } else {
        Answer::Unreached(unreached)
    })
}

/// Asks NetEase: a search for the song, and the lyrics of the one that
/// matches the track if one does. Two requests at most, and none for a
/// track there is too little known of to match.
fn ask_netease(wanted: &Wanted) -> Result<Option<Lyrics>, Unreached> {
    let Some(url) = netease::search_url(wanted) else {
        return Ok(None);
    };
    let found = http::get_text(&url, &netease::HEADERS).map_err(|error| {
        warn!("NetEase did not answer the search: {error}");
        Unreached
    })?;
    let song = match netease::read_search(&found, wanted) {
        Ok(Some(song)) => song,
        Ok(None) => {
            debug!("NetEase has no song that matches the track");
            return Ok(None);
        }
        Err(netease::Unreadable) => {
            warn!("NetEase's answer to the search could not be read");
            return Err(Unreached);
        }
    };
    let found = http::get_text(&netease::lyric_url(song), &netease::HEADERS).map_err(|error| {
        warn!("NetEase did not give the lyrics: {error}");
        Unreached
    })?;
    netease::read_lyric(&found).map_err(|netease::Unreadable| {
        warn!("NetEase's lyrics could not be read");
        Unreached
    })
}

/// Asks LRCLIB: first for the one record that matches the track, then, if
/// there is none, for a list of likely ones. Two requests at most.
fn ask_lrclib(wanted: &Wanted) -> Result<Option<Lyrics>, Unreached> {
    let headers = [("User-Agent", CLIENT), ("Lrclib-Client", CLIENT)];
    if let Some(url) = lrclib::get_url(wanted) {
        match http::get_text(&url, &headers) {
            Ok(json) => {
                if let Some(lyrics) = lrclib::read_record(&json) {
                    return Ok(Some(lyrics));
                }
            }
            Err(http::Error::Status(404)) => debug!("no exact match, searching"),
            Err(error) => {
                warn!("LRCLIB did not answer: {error}");
                return Err(Unreached);
            }
        }
    }
    match http::get_text(&lrclib::search_url(wanted), &headers) {
        Ok(json) => Ok(lrclib::read_search(&json, wanted)),
        Err(error) => {
            warn!("LRCLIB did not answer the search: {error}");
            Err(Unreached)
        }
    }
}

/// The music service's lyrics as the overlay shows them: in time if every
/// line says when it is sung, and as plain text otherwise. `None` if they
/// hold no words.
fn of_service(found: &lyrics::ServiceLyrics) -> Option<Lyrics> {
    if found.lines.iter().all(|line| line.text.trim().is_empty()) {
        return None;
    }
    if lyrics::is_timed(found) {
        let mut lines: Vec<Line> = found
            .lines
            .iter()
            .map(|line| Line {
                at_ms: line.at_ms.unwrap_or_default(),
                text: line.text.trim().to_owned(),
            })
            .collect();
        lines.sort_by_key(|line| line.at_ms);
        Some(Lyrics::Synced(lines))
    } else {
        let lines = found.lines.iter().map(|line| line.text.trim().to_owned());
        Some(Lyrics::Plain(lines.collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(lines: &[(Option<u64>, &str)]) -> lyrics::ServiceLyrics {
        lyrics::ServiceLyrics {
            lines: lines
                .iter()
                .map(|(at_ms, text)| lyrics::Line {
                    at_ms: *at_ms,
                    text: (*text).to_owned(),
                })
                .collect(),
            source: "Source: Somebody".to_owned(),
        }
    }

    #[test]
    fn the_services_lyrics_are_plain_unless_every_line_has_a_time() {
        let plain = service(&[(None, "one "), (None, ""), (None, "two")]);
        assert_eq!(
            of_service(&plain),
            Some(Lyrics::Plain(vec![
                "one".to_owned(),
                String::new(),
                "two".to_owned()
            ]))
        );
        let half = service(&[(Some(1000), "one"), (None, "two")]);
        assert!(matches!(of_service(&half), Some(Lyrics::Plain(_))));

        let timed = service(&[(Some(9000), "two"), (Some(2000), "one")]);
        let Some(Lyrics::Synced(lines)) = of_service(&timed) else {
            panic!("not timed");
        };
        assert_eq!((lines[0].at_ms, lines[0].text.as_str()), (2000, "one"));
        assert_eq!(lrc::line_at(&lines, 9500), Some(1));

        assert_eq!(of_service(&service(&[])), None);
        assert_eq!(of_service(&service(&[(None, " "), (None, "")])), None);
    }

    #[test]
    fn places_are_listed_as_a_sentence_opens() {
        assert_eq!(listed(&[NETEASE]), "NetEase Cloud Music");
        assert_eq!(listed(&[LRCLIB, SERVICE]), "LRCLIB and the music service");
        assert_eq!(listed(&[SERVICE]), "The music service");
        assert_eq!(
            listed(&[NETEASE, LRCLIB, SERVICE]),
            "NetEase Cloud Music, LRCLIB and the music service"
        );
        assert_eq!(listed(&[]), "");
    }
}

export!(LyricsOverlay);
