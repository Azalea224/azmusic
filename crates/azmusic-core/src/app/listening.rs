// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Following podcasts, and going on in a track where it was left.
//!
//! A source that keeps how far the listener got in its tracks
//! ([`Capability::Positions`]) is asked where to go on from each time
//! one of them is loaded, and told how far it got:
//!
//! - every [`BETWEEN_NOTES`] at most while it plays;
//! - when it is paused, and when playback leaves it: a stop, another
//!   track loaded over it, a failure, azmusic closing;
//! - when it has played to its end, after which there is no place in it.
//!
//! A track that never got as far as playing is told of nothing, so a
//! load that was replaced leaves the kept place as it was. Nor is one
//! whose place could not be learned, or that is still on its way to the
//! place it goes on from.
//!
//! **Everything said to a source about a place is said in the order it
//! came about, by one task** ([`keep_places`]): what is noted is put in
//! a line while the state is held, and where to go on from is asked at
//! the end of the same line, so that it is never asked before the place
//! the track was just left at has been told.
//!
//! Where a track goes on from is asked beside its load, never in it: a
//! load waits for no answer about a place, and the track is sent there
//! when it starts to play or when the answer comes, whichever is later.
//!
//! A track of any other source costs one look at what its source can do
//! each time it is loaded, and nothing while it plays.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use azmusic_model::{PodcastId, ProviderId, TrackId};
use azmusic_provider::{Capability, Listened, Provider, SessionCommand};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::{App, CoreError, Event, PlayerStatus, State};
use crate::offline::source::off_the_workers;

/// The least time between two notes of how far a track that plays has
/// got.
const BETWEEN_NOTES: Duration = Duration::from_secs(15);

/// How long a source is given to say where a track goes on from, and how
/// long a load waits for that. Past it the track plays from its
/// beginning and its place is left alone.
const PLACE_LIMIT: Duration = Duration::from_secs(3);

/// How long a source is given to take a note.
const NOTE_LIMIT: Duration = Duration::from_secs(5);

/// How long azmusic waits, as it closes, for the last place to be told.
const LAST_WORD: Duration = Duration::from_secs(3);

/// How near its end a track must have got for its end to count as
/// heard, and how near the end a place to go on from is none. An engine
/// reports a stream that broke off as ended.
const NEAR_THE_END: Duration = Duration::from_secs(30);

/// How far short of the place it is going on from a track may report
/// itself and count as there.
const NEARLY_THERE: Duration = Duration::from_secs(2);

/// How long a track may play on from somewhere else than the place it
/// was sent to before it is taken to be where it says it is: a server
/// that sends no part of a file leaves it playing from its start.
const ASTRAY_LIMIT: Duration = Duration::from_secs(5);

/// The most bytes of a list of shows to follow that are read from a
/// file. A list of five hundred shows is a tenth of this.
const LIST_LIMIT: u64 = 2 * 1024 * 1024;

/// The track that is loaded, where its source keeps how far the
/// listener got in it.
#[derive(Debug)]
pub(super) struct Listening {
    track: TrackId,
    /// The load it is of ([`State::load_generation`]).
    generation: u64,
    /// Where to go on from, until the engine or the source's player has
    /// been sent there.
    resume: Option<Duration>,
    /// The place it was sent to and has yet to report itself at. Until
    /// then where it says it is, is where it was before.
    settling: Option<Duration>,
    /// Where it first said it was while on its way there.
    astray_from: Option<Duration>,
    /// The place it was last told to be left at by a pause, which is not
    /// told again while it has not moved.
    told: Option<Duration>,
    /// Whether it has begun to play. Nothing is noted of one that has
    /// not.
    begun: bool,
    /// When how far it got was last noted.
    noted: Instant,
}

/// The line to the task that speaks to the sources about places.
#[derive(Debug)]
pub(super) struct Places {
    words: mpsc::UnboundedSender<Word>,
    /// Set once azmusic has closed: nothing more is said to a source.
    closed: Arc<AtomicBool>,
}

/// One thing to say to a source, or to do, in its turn.
enum Word {
    /// How far a track got.
    Note(TrackId, Listened),
    /// Where a track goes on from. Answered with `None` when its source
    /// did not say.
    Ask(TrackId, oneshot::Sender<Option<Option<Duration>>>),
    /// Everything before this has been said.
    Flush(oneshot::Sender<()>),
}

/// Says to the sources what is put in the line, one thing at a time and
/// in order, until the core has gone.
async fn keep_places(
    providers: Arc<BTreeMap<ProviderId, Arc<dyn Provider>>>,
    mut words: mpsc::UnboundedReceiver<Word>,
    closed: Arc<AtomicBool>,
) {
    while let Some(word) = words.recv().await {
        // The sources' programs are ended once azmusic has closed, and
        // one that is asked after that starts again.
        let open = !closed.load(Ordering::Relaxed);
        match word {
            Word::Note(track, heard) => {
                let Some(provider) = providers.get(track.provider()).filter(|_| open) else {
                    continue;
                };
                let noting = provider.note_position(&track, heard);
                match tokio::time::timeout(NOTE_LIMIT, noting).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::debug!(%track, %error, "how far a track got could not be noted");
                    }
                    Err(_) => tracing::debug!(%track, "noting how far a track got took too long"),
                }
            }
            Word::Ask(track, answer) => {
                // Whoever asked has given up waiting, as when the notes
                // before this one took their time: the answer would be
                // heard by nobody.
                if answer.is_closed() {
                    continue;
                }
                let place = match providers.get(track.provider()).filter(|_| open) {
                    Some(provider) => {
                        let asking = provider.resume_at(&track);
                        match tokio::time::timeout(PLACE_LIMIT, asking).await {
                            Ok(Ok(place)) => Some(place),
                            Ok(Err(error)) => {
                                tracing::debug!(%track, %error, "where a track goes on from was not said");
                                None
                            }
                            Err(_) => None,
                        }
                    }
                    None => None,
                };
                let _ = answer.send(place);
            }
            Word::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

impl State {
    /// Puts a note in the line, if there is one: there is none until a
    /// track was loaded whose source keeps places.
    fn note(&self, track: TrackId, heard: Listened) {
        if let Some(places) = &self.places {
            let _ = places.words.send(Word::Note(track, heard));
        }
    }

    /// The track the engine or a player was handed has begun to play:
    /// from here on how far it gets is noted. Answers where it is to be
    /// sent first, if it goes on from somewhere.
    pub(super) fn listening_began(&mut self) -> Option<Duration> {
        let listening = self.listening.as_mut()?;
        if listening.generation != self.load_generation || listening.begun {
            return None;
        }
        // How long a broadcast was listened to is no place in it.
        if self.live {
            self.listening = None;
            return None;
        }
        listening.begun = true;
        listening.noted = Instant::now();
        let length = self.duration;
        let place = listening
            .resume
            .take()
            .filter(|place| length.is_none_or(|length| *place + NEAR_THE_END < length));
        listening.settling = place;
        listening.astray_from = None;
        if let Some(place) = place {
            self.position = place;
        }
        place
    }

    /// The track that plays says where it is. Notes it when the last
    /// note is old enough.
    pub(super) fn heard_so_far(&mut self, position: Duration) {
        let Some(listening) = self.listening.as_mut() else {
            return;
        };
        if listening.generation != self.load_generation || !listening.begun {
            return;
        }
        if let Some(place) = listening.settling {
            if position + NEARLY_THERE < place {
                // One that goes on playing from somewhere else was not
                // taken there, and never will be: it is where it says.
                let from = *listening.astray_from.get_or_insert(position);
                if position < from + ASTRAY_LIMIT {
                    return;
                }
            }
            listening.settling = None;
            listening.astray_from = None;
        }
        if self.status != PlayerStatus::Playing || listening.noted.elapsed() < BETWEEN_NOTES {
            return;
        }
        listening.noted = Instant::now();
        let track = listening.track.clone();
        self.note(track, Listened::SoFar(position));
    }

    /// The track was paused where it is.
    pub(super) fn paused_here(&mut self) {
        let Some(listening) = self.listening.as_mut() else {
            return;
        };
        if listening.generation != self.load_generation
            || !listening.begun
            || listening.settling.is_some()
        {
            return;
        }
        listening.noted = Instant::now();
        listening.told = Some(self.position);
        let track = listening.track.clone();
        self.note(track, Listened::LeftAt(self.position));
    }

    /// The user chose a place in the track: it no longer goes anywhere
    /// by itself.
    pub(super) fn sought(&mut self) {
        // Also for a track whose source has yet to say where it goes on
        // from: the answer then comes too late to be gone by.
        self.chose_a_place = Some(self.load_generation);
        if let Some(listening) = self.listening.as_mut() {
            listening.resume = None;
            listening.settling = None;
            listening.astray_from = None;
        }
    }

    /// Playback is leaving the track that was loaded, wherever it had
    /// got to. Called before the position is another track's.
    pub(super) fn leave(&mut self) {
        let Some(listening) = self.listening.take() else {
            return;
        };
        // A place a pause told, and that has not moved since, is not
        // told again: for an add-on that would start its program anew.
        if listening.begun && listening.settling.is_none() && listening.told != Some(self.position)
        {
            self.note(listening.track, Listened::LeftAt(self.position));
        }
    }

    /// The track that was loaded has ended. An end that comes well
    /// before its length is a stream that broke off, and is the place
    /// it was left at.
    pub(super) fn leave_at_the_end(&mut self) {
        let Some(listening) = self.listening.take() else {
            return;
        };
        if !listening.begun || listening.settling.is_some() {
            return;
        }
        let broke_off = self
            .duration
            .is_some_and(|length| self.position + NEAR_THE_END < length);
        let heard = if broke_off {
            Listened::LeftAt(self.position)
        } else {
            Listened::ToTheEnd
        };
        self.note(listening.track, heard);
    }
}

impl App {
    /// Whether a track's source keeps how far the listener got in it.
    fn keeps_places(&self, track: &TrackId) -> bool {
        self.providers
            .get(track.provider())
            .is_some_and(|provider| provider.capabilities().has(Capability::Positions))
    }

    /// Asks a track's source where it goes on from, after everything
    /// that is still to be told of places. `None` when the source did
    /// not say in time, or azmusic is closing.
    async fn place_in(&self, track: &TrackId) -> Option<Option<Duration>> {
        // One the user has yet to agree to is asked nothing.
        self.provider(track.provider()).ok()?;
        let (answer, heard) = oneshot::channel();
        {
            let mut state = self.lock();
            if state.closing {
                return None;
            }
            let places = state.places.get_or_insert_with(|| {
                let (words, line) = mpsc::unbounded_channel();
                let closed = Arc::new(AtomicBool::new(false));
                // Holds the providers and not the core: it ends when
                // the core has gone.
                tokio::spawn(keep_places(self.providers.clone(), line, closed.clone()));
                Places { words, closed }
            });
            places.words.send(Word::Ask(track.clone(), answer)).ok()?;
        }
        tokio::time::timeout(PLACE_LIMIT, heard).await.ok()?.ok()?
    }

    /// Begins to listen to the track of load `generation`, if its source
    /// keeps how far the listener got: learns where it goes on from, on
    /// a task of its own, so that no load waits for it. The track is
    /// sent there as it starts to play, or at once if it plays already
    /// by the time its source has answered. For any other track this
    /// asks nobody and starts nothing.
    pub(super) fn follow_place(&self, track: &TrackId, generation: u64) {
        if !self.keeps_places(track) {
            return;
        }
        let (app, track) = (self.clone(), track.clone());
        tokio::spawn(async move {
            let Some(resume) = app.place_in(&track).await else {
                // Its place is not known, so nothing is noted over it.
                return;
            };
            let (session, place) = {
                let mut state = app.lock();
                let state = &mut *state;
                if state.load_generation != generation || state.closing {
                    return;
                }
                // A place the user picked meanwhile is the place to be.
                let resume = resume.filter(|_| state.chose_a_place != Some(generation));
                state.listening = Some(Listening {
                    track,
                    generation,
                    resume,
                    settling: None,
                    astray_from: None,
                    told: None,
                    begun: false,
                    noted: Instant::now(),
                });
                // Still on its way, or waiting paused: it is sent there
                // when it is heard to play.
                if state.status != PlayerStatus::Playing {
                    return;
                }
                let Some(place) = state.listening_began() else {
                    return;
                };
                match &state.own_player {
                    Some(own) => (own.session.clone(), place),
                    None => {
                        // Told while the state is held, so that it
                        // cannot reach a stream loaded since.
                        let _ = app.engine.seek(place);
                        return;
                    }
                }
            };
            if let Err(error) = session.command(SessionCommand::Seek(place)).await {
                tracing::debug!(%error, "the provider's player did not go on from where the track was left");
            }
        });
    }

    /// The same for the track the engine went on to by itself, which is
    /// playing by now.
    pub(super) fn listen_to_what_followed(&self) {
        let current = {
            let state = self.lock();
            let current = state.queue.current().map(|track| track.id.clone());
            current.map(|track| (track, state.load_generation))
        };
        if let Some((track, generation)) = current {
            self.follow_place(&track, generation);
        }
    }

    /// The last of [`App::shut_down`] that is about places: waits, within
    /// reason, until the sources have been told all there is, and sees
    /// to it that they are told nothing after.
    pub(super) async fn last_places(&self) {
        let (flushed, closed) = {
            let state = self.lock();
            let Some(places) = &state.places else {
                return;
            };
            let (done, flushed) = oneshot::channel();
            let _ = places.words.send(Word::Flush(done));
            (flushed, places.closed.clone())
        };
        if tokio::time::timeout(LAST_WORD, flushed).await.is_err() {
            tracing::debug!("a source took too long to note where a track was left");
        }
        closed.store(true, Ordering::Relaxed);
    }

    /// [`Command::SetSubscribed`](super::Command::SetSubscribed).
    pub(super) async fn set_subscribed(
        &self,
        podcast: PodcastId,
        on: bool,
    ) -> Result<(), CoreError> {
        let provider = self.provider(podcast.provider())?;
        let answer = provider.set_subscribed(&podcast, on).await;
        self.told(podcast.provider(), answer)?;
        self.emit(Event::SubscriptionChanged { podcast, on });
        Ok(())
    }

    /// [`Command::ImportSubscriptions`](super::Command::ImportSubscriptions).
    pub(super) async fn import_subscriptions(
        &self,
        provider: ProviderId,
        file: &Path,
    ) -> Result<(), CoreError> {
        let source = self.provider(&provider)?;
        let file = file.to_owned();
        let read = off_the_workers(move || read_list(&file)).await;
        let list = match read {
            Ok(Ok(list)) => list,
            Ok(Err(why)) => {
                self.emit_error(why.to_owned());
                return Ok(());
            }
            Err(error) => return self.told(&provider, Err(error)),
        };
        let answer = source.import_subscriptions(&list).await;
        let imported = self.told(&provider, answer)?;
        self.emit(Event::SubscriptionsImported { provider, imported });
        Ok(())
    }
}

/// Reads a list of shows from a file the user picked, or says in words
/// why not. Only an ordinary file is read, and only so much of it.
fn read_list(file: &Path) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;

    const UNREADABLE: &str = "That file could not be read.";
    // Asked of the path before it is opened: opening a pipe waits for
    // whoever writes to it, for good where nobody does.
    if !std::fs::metadata(file).map_err(|_| UNREADABLE)?.is_file() {
        return Err(UNREADABLE);
    }
    let opened = std::fs::File::open(file).map_err(|_| UNREADABLE)?;
    let about = opened.metadata().map_err(|_| UNREADABLE)?;
    if !about.is_file() {
        return Err(UNREADABLE);
    }
    let mut list = Vec::new();
    opened
        .take(LIST_LIMIT + 1)
        .read_to_end(&mut list)
        .map_err(|_| UNREADABLE)?;
    if list.len() as u64 > LIST_LIMIT {
        return Err("That file is too big to be a list of podcasts.");
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_is_not_waited_at_for_a_list() {
        let folder = std::env::temp_dir().join(format!("azmusic-list-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a scratch folder");
        let pipe = folder.join("list.opml");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        // Nobody writes to it: opening it would never come back.
        assert_eq!(read_list(&pipe), Err("That file could not be read."));
        assert!(read_list(&folder).is_err());
        assert!(read_list(&folder.join("nothing")).is_err());
        std::fs::write(folder.join("a.opml"), "<opml/>").expect("written");
        assert_eq!(read_list(&folder.join("a.opml")), Ok(b"<opml/>".to_vec()));
        std::fs::remove_dir_all(&folder).expect("removed");
    }
}
