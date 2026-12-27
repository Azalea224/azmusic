// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving songs to play with no network: the queue of saves, the offline
//! playlists, and playing a saved song from its file.
//!
//! What is kept is the store's ([`crate::offline`]); this is the
//! [`App`]'s side of it. The rules kept here:
//!
//! - **One save at a time, with a pause between two** ([`SAVE_GAP`]).
//!   For a service such as YouTube Music every save is a request to the
//!   service, and a burst of them gets the address refused as a
//!   program's. Three failures in a row from one source end the batch
//!   for that source's songs for the same reason: a refused address is
//!   not to be hammered. Only a save the source was asked for counts,
//!   and another source's songs go on.
//! - **A provider is believed in nothing.** What it says it wrote is
//!   checked by the store before it counts, and whatever a save that
//!   failed or was given up left behind is removed.
//! - **A provider that is switched off is asked nothing**, and neither
//!   is one that has something to say first
//!   ([`Provider::save_notice`](azmusic_provider::Provider::save_notice))
//!   until the user has agreed to it.
//! - **A saved song plays from its file.** [`App::saved_stream`] is
//!   asked before any provider is, so the song's service is asked for no
//!   stream, and a song of a provider with a player of its own plays in
//!   azmusic's engine.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use azmusic_model::{Playlist, PlaylistId, ProviderId, Track, TrackId};
use azmusic_provider::{Capability, ProviderError, ResolveOptions, StreamDescriptor};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::{App, CoreError, Event, STOP_TIMEOUT, State};
use crate::offline::source::off_the_workers;
use crate::offline::store::{Audio, Refused, Store};
use crate::offline::{FailedSave, OFFLINE_SOURCE, OfflineUsage, SaveNotice, SaveState, Saves};

/// How long to wait between two saves that asked a provider.
const SAVE_GAP: Duration = Duration::from_secs(2);

/// How long one save may take. A song is fetched in seconds and an
/// episode of some hours in minutes; what takes longer is stuck.
const SAVE_LIMIT: Duration = Duration::from_secs(15 * 60);

/// How many saves may fail one after another before the rest of the
/// batch is given up.
const FAILURES_IN_A_ROW: u32 = 3;

/// What a track is told when the batch was given up before its turn.
const NOT_TRIED: &str = "Not tried: three songs of the same source could not be saved, one after \
     another. Ask again to try once more.";

/// The tracks that wait to be saved, and how the saving goes.
#[derive(Debug)]
pub(super) struct SaveQueue {
    /// The tracks to save, in the order they were asked for.
    waiting: VecDeque<Track>,
    /// The track being saved.
    current: Option<Current>,
    /// The tracks that could not be saved, in the order they failed.
    failed: Vec<FailedSave>,
    /// How many were saved since the queue was last empty.
    done: usize,
    /// How many could not be saved since then.
    not_saved: usize,
    /// For each source, how many of its songs failed one after another,
    /// up to now. Only a save the source was asked for counts: the rule
    /// is there for a service that refuses, and a song nobody could be
    /// asked about says nothing of one.
    failures_in_a_row: HashMap<ProviderId, u32>,
    /// Whether a failure was told to the user since the queue was last
    /// empty. The first is; an album that cannot be saved is one
    /// message, not twelve.
    told: bool,
    /// Whether what a source had to say about a song it saved was
    /// passed on since the queue was last empty. The first is, for the
    /// same reason.
    noted: bool,
    /// Whether the task that saves is at work.
    running: bool,
    /// That task, to be waited for when the application closes.
    task: Option<JoinHandle<()>>,
    /// Counts the saves begun. A save that ends finds out by its number
    /// whether it is still the one wanted.
    jobs: u64,
    /// [`SAVE_GAP`] and [`SAVE_LIMIT`], apart from in tests.
    gap: Duration,
    limit: Duration,
    /// What [`App::save_notice`] last answered, to tell when it changes.
    notice: Option<SaveNotice>,
}

impl Default for SaveQueue {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
            current: None,
            failed: Vec::new(),
            done: 0,
            not_saved: 0,
            failures_in_a_row: HashMap::new(),
            told: false,
            noted: false,
            running: false,
            task: None,
            jobs: 0,
            gap: SAVE_GAP,
            limit: SAVE_LIMIT,
            notice: None,
        }
    }
}

/// The save under way.
#[derive(Debug)]
struct Current {
    /// Its number ([`SaveQueue::jobs`]).
    job: u64,
    track: Track,
    /// Dropped with this, which is how the task learns that the save is
    /// no longer wanted.
    _wanted: watch::Sender<()>,
}

/// How one save ended.
enum Outcome {
    /// The track is saved. Whether it is the first thing the library
    /// holds, and what its source had to say about the file.
    Saved { first: bool, note: Option<String> },
    /// It could not be saved, and why. Whether the provider was asked,
    /// and whether what it answered is about this one song and says
    /// nothing of the source ([`ProviderError::NotForSaving`]).
    Failed {
        reason: String,
        asked: bool,
        only_this: bool,
    },
    /// It was given up: someone took it out of the queue.
    GivenUp,
}

/// Held by the task that saves. If the task ends by a panic, in a
/// provider's `save` say, the queue is left as if nothing were at work,
/// so that the next song asked for starts another task: otherwise
/// nothing would be saved again until azmusic was started afresh.
struct AtWork(App);

impl Drop for AtWork {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let reason = "Saving stopped unexpectedly.";
        let track = {
            let mut state = self.0.lock();
            let saves = &mut state.saves;
            saves.running = false;
            let track = saves.current.take().map(|now| now.track);
            saves.not_saved += usize::from(track.is_some());
            saves.failed.extend(track.iter().map(|track| FailedSave {
                track: track.clone(),
                reason: reason.to_owned(),
            }));
            track
        };
        if let Some(track) = track {
            self.0
                .save_changed([track.id], SaveState::Failed(reason.to_owned()));
        }
        self.0.emit(Event::SavesChanged);
    }
}

impl SaveQueue {
    /// Forgets how the batch before went.
    fn begin_batch(&mut self) {
        self.done = 0;
        self.not_saved = 0;
        self.failures_in_a_row.clear();
        self.told = false;
        self.noted = false;
    }

    fn is_current(&self, job: u64) -> bool {
        self.current.as_ref().is_some_and(|now| now.job == job)
    }

    /// Takes a track out of everything but what is saved: the ones that
    /// wait, the one being saved, the ones that failed. Says whether it
    /// was in any.
    fn drop_track(&mut self, id: &TrackId) -> bool {
        let before = self.waiting.len() + self.failed.len();
        self.waiting.retain(|track| &track.id != id);
        self.failed.retain(|failed| &failed.track.id != id);
        let was_current = self
            .current
            .take_if(|current| &current.track.id == id)
            .is_some();
        was_current || before != self.waiting.len() + self.failed.len()
    }
}

impl App {
    /// Sets the pause between two saves and the longest a save may take.
    /// The tests that are not about them do without the pause.
    #[cfg(test)]
    pub(super) fn set_save_pace(&self, gap: Duration, limit: Duration) {
        let mut state = self.lock();
        state.saves.gap = gap;
        state.saves.limit = limit;
    }

    /// Waits until the task that saves has nothing left it may save.
    #[cfg(test)]
    pub(super) async fn saves_settled(&self) {
        loop {
            let task = self.lock().saves.task.take();
            match task {
                Some(task) => task.await.expect("the task that saves does not panic"),
                None => break,
            }
        }
    }

    /// The id of the source that lists what was saved and the offline
    /// playlists, in a run that has a folder to keep them in. `None` in
    /// one that has not: nothing can be saved there, and the interface
    /// has nothing about saving to offer.
    pub fn offline_source(&self) -> Option<ProviderId> {
        self.offline.as_ref()?;
        self.listed
            .iter()
            .find(|id| id.as_str() == OFFLINE_SOURCE)
            .cloned()
    }

    /// The offline library, if `provider` is the source that shows it.
    pub(super) fn offline_for(&self, provider: &ProviderId) -> Option<Arc<Store>> {
        self.offline
            .clone()
            .filter(|_| provider.as_str() == OFFLINE_SOURCE)
    }

    /// The offline library, or the failure to tell whoever asked for
    /// something that needs it. The window is told too.
    fn offline_library(&self) -> Result<Arc<Store>, CoreError> {
        self.offline.clone().ok_or_else(|| {
            let error = CoreError::NoOfflineLibrary;
            self.emit_error(error.to_string());
            error
        })
    }

    /// Whether a track is saved, as far as is known without looking for
    /// its file.
    pub(super) fn is_saved(&self, id: &TrackId) -> bool {
        self.offline
            .as_ref()
            .is_some_and(|store| store.is_saved(id))
    }

    /// How a track stands with being saved to play with no network.
    /// Answered from memory: this is asked for every row of a list.
    pub fn save_state(&self, track: &TrackId) -> SaveState {
        {
            let state = self.lock();
            let saves = &state.saves;
            if saves
                .current
                .as_ref()
                .is_some_and(|now| &now.track.id == track)
            {
                return SaveState::Saving;
            }
            if saves.waiting.iter().any(|waiting| &waiting.id == track) {
                return SaveState::Waiting;
            }
            if let Some(failed) = saves.failed.iter().find(|failed| &failed.track.id == track) {
                return SaveState::Failed(failed.reason.clone());
            }
        }
        if self.is_saved(track) {
            SaveState::Saved
        } else {
            SaveState::No
        }
    }

    /// How the saving of songs stands.
    pub fn saves(&self) -> Saves {
        let state = self.lock();
        let saves = &state.saves;
        Saves {
            waiting: saves.waiting.len(),
            current: saves.current.as_ref().map(|now| now.track.clone()),
            done: saves.done,
            not_saved: saves.not_saved,
            failed: saves.failed.clone(),
        }
    }

    /// What a source wants the user to know before it saves a song for
    /// the first time, while songs of it wait for the answer: the first
    /// such source, if there are several. `None` when nothing waits for
    /// an answer. Answer with [`Command::AnswerSaveNotice`].
    ///
    /// [`Command::AnswerSaveNotice`]: super::Command::AnswerSaveNotice
    pub fn save_notice(&self) -> Option<SaveNotice> {
        self.notice_of(&self.lock())
    }

    /// The playlists kept on this computer alone, the one made last
    /// first. Each can be opened with [`App::playlist`].
    pub fn offline_playlists(&self) -> Vec<Playlist> {
        self.offline
            .as_ref()
            .map(|store| store.playlists())
            .unwrap_or_default()
    }

    /// How many songs are saved and how much room they take.
    pub fn offline_usage(&self) -> OfflineUsage {
        self.offline
            .as_ref()
            .map(|store| store.usage())
            .unwrap_or_default()
    }

    /// What a provider has to say before it saves, if the user has not
    /// agreed to it yet. Tracks of such a provider are held back.
    fn unanswered(&self, provider: &ProviderId, agreed: &[String]) -> Option<String> {
        if agreed.iter().any(|id| id == provider.as_str()) {
            return None;
        }
        self.providers.get(provider)?.save_notice()
    }

    fn notice_of(&self, state: &State) -> Option<SaveNotice> {
        let agreed = &state.settings.offline.agreed;
        let (provider, words) = state.saves.waiting.iter().find_map(|track| {
            let provider = track.id.provider();
            Some((provider, self.unanswered(provider, agreed)?))
        })?;
        Some(SaveNotice {
            provider: provider.clone(),
            name: self.providers.get(provider)?.display_name().to_owned(),
            words,
            waiting: state
                .saves
                .waiting
                .iter()
                .filter(|track| track.id.provider() == provider)
                .count(),
        })
    }

    /// Tells listeners that the queue of saves changed, and that what a
    /// source has to say first did, if it did.
    fn saves_changed(&self) {
        self.emit(Event::SavesChanged);
        let changed = {
            let mut state = self.lock();
            let now = self.notice_of(&state);
            let changed = state.saves.notice != now;
            state.saves.notice = now;
            changed
        };
        if changed {
            self.emit(Event::SaveNoticeChanged);
        }
    }

    /// Tells listeners how tracks now stand: once for all of them. There
    /// may be thousands, and one event for each would push everything
    /// else out of the channel before anyone had heard it.
    fn save_changed(&self, tracks: impl Into<Arc<[TrackId]>>, state: SaveState) {
        let tracks = tracks.into();
        if !tracks.is_empty() {
            self.emit(Event::SaveChanged { tracks, state });
        }
    }

    /// Starts the task that saves, unless it is at work or has nothing
    /// it may save. Called with the state held, so that a track queued
    /// as the task ends is never left waiting for nobody.
    fn start_saving(&self, state: &mut State, store: &Arc<Store>) {
        // A save is a request to a source, and its program would be
        // left running: none begins once azmusic is closing.
        if state.closing {
            state.saves.waiting.clear();
            return;
        }
        let agreed = &state.settings.offline.agreed;
        let anything = state
            .saves
            .waiting
            .iter()
            .any(|track| self.unanswered(track.id.provider(), agreed).is_none());
        if state.saves.running || !anything {
            return;
        }
        // Nothing was being saved: this begins another batch, with its
        // own count of what went wrong and its own first failure to
        // tell. So too when what waited for the user's answer starts
        // after the rest has ended.
        state.saves.begin_batch();
        state.saves.running = true;
        let (app, store) = (self.clone(), store.clone());
        state.saves.task = Some(tokio::spawn(async move { app.run_saves(store).await }));
    }

    /// Puts tracks in the queue of saves, but for the ones that are
    /// saved, wait or are being saved already. With `only_if_able`, the
    /// tracks of a source that cannot save are passed over too: they
    /// were not asked to be saved, only listed.
    fn queue_saves(&self, store: &Arc<Store>, tracks: Vec<Track>, only_if_able: bool) {
        // Asked before the state is held: `can_save` looks at it too.
        let able: HashSet<ProviderId> = tracks
            .iter()
            .map(|track| track.id.provider())
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|provider| self.can_save(provider))
            .cloned()
            .collect();
        let queued: Vec<TrackId> = {
            let mut state = self.lock();
            let state = &mut *state;
            let mut queued = Vec::new();
            for track in tracks {
                // With the song's own picture, not the saved cover a
                // list of the Offline source showed it with.
                let track = store.as_kept(track);
                let id = &track.id;
                let saves = &mut state.saves;
                let known = saves.waiting.iter().any(|waiting| &waiting.id == id)
                    || saves
                        .current
                        .as_ref()
                        .is_some_and(|now| &now.track.id == id)
                    || store.is_saved(id);
                if known || (only_if_able && !able.contains(id.provider())) {
                    continue;
                }
                if !saves.running || (saves.waiting.is_empty() && saves.current.is_none()) {
                    // Nothing was being saved: this begins another
                    // batch.
                    saves.begin_batch();
                }
                // Asked for again, it is tried again.
                saves.failed.retain(|failed| &failed.track.id != id);
                queued.push(id.clone());
                saves.waiting.push_back(track);
            }
            self.start_saving(state, store);
            queued
        };
        if queued.is_empty() {
            return;
        }
        self.save_changed(queued, SaveState::Waiting);
        self.saves_changed();
    }

    /// Whether a source could be asked to save a song right now: it is
    /// one of this run's, switched on, and saves.
    fn can_save(&self, provider: &ProviderId) -> bool {
        self.on().contains(provider) && self.can(provider, Capability::Saving)
    }

    /// [`Command::SaveTracks`](super::Command::SaveTracks).
    ///
    /// Of a page that mixes sources, the songs whose source cannot save
    /// are passed over: an offline playlist holds files of this computer
    /// beside a service's songs, and "save these" means the ones that
    /// can be. Where none can, they are all queued, so that the user is
    /// told why in the source's own words.
    pub(super) fn save_tracks(&self, tracks: Vec<Track>) -> Result<(), CoreError> {
        let store = self.offline_library()?;
        let some_can = tracks
            .iter()
            .any(|track| self.can_save(track.id.provider()));
        self.queue_saves(&store, tracks, some_can);
        Ok(())
    }

    /// [`Command::CancelSaves`](super::Command::CancelSaves).
    pub(super) fn cancel_saves(&self) {
        let dropped: Vec<TrackId> = {
            let mut state = self.lock();
            let saves = &mut state.saves;
            let waiting = saves.waiting.drain(..).map(|track| track.id);
            let mut dropped: Vec<TrackId> = waiting.collect();
            // Letting go of it is what ends the save under way.
            dropped.extend(saves.current.take().map(|now| now.track.id));
            dropped
        };
        if dropped.is_empty() {
            return;
        }
        self.save_changed(dropped, SaveState::No);
        self.saves_changed();
    }

    /// [`Command::RemoveSaved`](super::Command::RemoveSaved).
    pub(super) async fn remove_saved(&self, tracks: Vec<TrackId>) -> Result<(), CoreError> {
        let store = self.offline_library()?;
        let mut changed: Vec<TrackId> = {
            let mut state = self.lock();
            tracks
                .iter()
                .filter(|track| state.saves.drop_track(track))
                .cloned()
                .collect()
        };
        let removed = {
            let (store, tracks) = (store.clone(), tracks);
            off_the_workers(move || store.forget(&tracks)).await?
        };
        let known: HashSet<TrackId> = changed.iter().cloned().collect();
        changed.extend(removed.iter().filter(|id| !known.contains(id)).cloned());
        if !changed.is_empty() {
            self.save_changed(changed, SaveState::No);
            self.saves_changed();
        }
        self.saved_set_changed(&removed);
        Ok(())
    }

    /// Sees to what follows from tracks having become saved, or no
    /// longer being so: the pages of the Offline source are out of date,
    /// and a stream kept for one of the tracks is of the wrong kind. If
    /// one is the track that plays next it is found again, from its file
    /// or from its service as it now stands; no other track is asked
    /// about.
    fn saved_set_changed(&self, tracks: &[TrackId]) {
        if tracks.is_empty() {
            return;
        }
        let follows = {
            let mut state = self.lock();
            for track in tracks {
                state.streams.forget(track);
            }
            let next = |track: Option<&Track>| track.is_some_and(|next| tracks.contains(&next.id));
            next(state.queue.following()) || next(state.queue.upcoming())
        };
        if follows {
            self.prepare_next();
        }
        if let Some(offline) = self.offline_source() {
            self.emit(Event::SourceRefreshed(offline));
        }
    }

    /// Switches the Offline source on, unless it is. Done when the
    /// library first holds something: a source that lists nothing is not
    /// worth a place in the switcher, and one the user filled is. If the
    /// user switches it off afterwards it stays off.
    fn show_offline_source(&self) {
        let Some(offline) = self.offline_source() else {
            return;
        };
        // What is on now, the first source included where the settings
        // name none: writing only this one would switch that one off.
        let mut now_on = self.on();
        if now_on.contains(&offline) {
            return;
        }
        now_on.push(offline);
        let before = self.source();
        self.set_on(&now_on);
        if self.source() != before {
            self.emit(Event::SourceChanged);
        }
    }

    /// The tracks with these ids as the offline library knows them, for
    /// a command that names tracks by id alone. One it has never seen
    /// cannot be listed: nothing would be known of it but its id.
    pub(super) fn known_offline(
        &self,
        store: &Store,
        tracks: &[TrackId],
    ) -> Result<Vec<Track>, CoreError> {
        let known: Result<Vec<Track>, ProviderError> = tracks
            .iter()
            .map(|id| {
                store
                    .known(id)
                    .ok_or_else(|| ProviderError::NotFound(id.to_string()))
            })
            .collect();
        match self.offline_source() {
            Some(offline) => self.told(&offline, known),
            None => Ok(known?),
        }
    }

    /// Passes on what the store answered about a change the user asked
    /// for, telling the window of a failure.
    fn stored<T>(
        &self,
        answer: Result<Result<T, ProviderError>, ProviderError>,
    ) -> Result<T, CoreError> {
        let answer = answer.and_then(|inner| inner);
        if let Err(error) = &answer {
            self.emit_error(error.to_string());
        }
        Ok(answer?)
    }

    /// [`Command::CreateOfflinePlaylist`](super::Command::CreateOfflinePlaylist).
    pub(super) async fn create_offline_playlist(
        &self,
        title: String,
        tracks: Vec<Track>,
    ) -> Result<(), CoreError> {
        let store = self.offline_library()?;
        let made = {
            let (store, tracks) = (store.clone(), tracks.clone());
            off_the_workers(move || store.create_playlist(&title, tracks)).await
        };
        let (playlist, first) = self.stored(made)?;
        self.emit(Event::PlaylistCreated(playlist));
        self.queue_saves(&store, tracks, true);
        if first {
            self.show_offline_source();
        }
        Ok(())
    }

    /// [`Command::AddToOfflinePlaylist`](super::Command::AddToOfflinePlaylist).
    pub(super) async fn add_to_offline_playlist(
        &self,
        playlist: PlaylistId,
        tracks: Vec<Track>,
    ) -> Result<(), CoreError> {
        let store = self.offline_library()?;
        let added = {
            let (store, playlist, tracks) = (store.clone(), playlist.clone(), tracks.clone());
            off_the_workers(move || store.add_to_playlist(&playlist, tracks)).await
        };
        self.stored(added)?;
        self.emit(Event::PlaylistChanged(playlist));
        // The ones it listed already too: a song in an offline playlist
        // is one to have saved.
        self.queue_saves(&store, tracks, true);
        Ok(())
    }

    /// [`Command::AnswerSaveNotice`](super::Command::AnswerSaveNotice).
    pub(super) fn answer_save_notice(
        &self,
        provider: &ProviderId,
        agreed: bool,
    ) -> Result<(), CoreError> {
        let has_notice = self.known(provider)?.save_notice().is_some();
        if agreed {
            if has_notice {
                self.change_settings(|settings| {
                    let agreed = &mut settings.offline.agreed;
                    if !agreed.iter().any(|id| id == provider.as_str()) {
                        agreed.push(provider.as_str().to_owned());
                    }
                });
            }
            if let Some(store) = &self.offline {
                self.start_saving(&mut self.lock(), store);
            }
            self.saves_changed();
            return Ok(());
        }
        let dropped: Vec<TrackId> = {
            let mut state = self.lock();
            let state = &mut *state;
            // Only what waits for the answer: what was agreed to before
            // is not undone by a late "no".
            if self
                .unanswered(provider, &state.settings.offline.agreed)
                .is_none()
            {
                return Ok(());
            }
            let (dropped, kept) = std::mem::take(&mut state.saves.waiting)
                .into_iter()
                .partition(|track| track.id.provider() == provider);
            state.saves.waiting = kept;
            dropped.into_iter().map(|track: Track| track.id).collect()
        };
        self.save_changed(dropped, SaveState::No);
        self.saves_changed();
        Ok(())
    }

    /// Gives up the save under way and everything that waits, and waits
    /// a moment for the provider to have let go of it. For when the
    /// application closes: what was not saved is asked for again by
    /// whoever wants it.
    pub(super) async fn end_saves(&self) {
        let task = {
            let mut state = self.lock();
            let saves = &mut state.saves;
            saves.waiting.clear();
            // Only a save under way has anything to end: a program a
            // provider started, half a file.
            saves.current.take().and_then(|_| saves.task.take())
        };
        if let Some(task) = task
            && tokio::time::timeout(STOP_TIMEOUT, task).await.is_err()
        {
            tracing::debug!("the save under way took too long to end");
        }
    }

    /// Saves what waits, one track after another, until nothing waits
    /// that may be saved.
    async fn run_saves(self, store: Arc<Store>) {
        let _at_work = AtWork(self.clone());
        loop {
            let next = {
                let mut state = self.lock();
                let state = &mut *state;
                let agreed = &state.settings.offline.agreed;
                // The first whose source has nothing left to say.
                let at = state
                    .saves
                    .waiting
                    .iter()
                    .position(|track| self.unanswered(track.id.provider(), agreed).is_none());
                let saves = &mut state.saves;
                match at.and_then(|at| saves.waiting.remove(at)) {
                    Some(track) => {
                        saves.jobs += 1;
                        let (wanted, unwanted) = watch::channel(());
                        saves.current = Some(Current {
                            job: saves.jobs,
                            track: track.clone(),
                            _wanted: wanted,
                        });
                        Some((saves.jobs, track, unwanted, saves.limit))
                    }
                    None => {
                        saves.running = false;
                        None
                    }
                }
            };
            let Some((job, track, unwanted, limit)) = next else {
                break;
            };
            self.save_changed([track.id.clone()], SaveState::Saving);
            self.saves_changed();

            let outcome = self.save_one(&store, &track, unwanted, limit).await;
            let asked = !matches!(outcome, Outcome::Failed { asked: false, .. });
            self.save_ended(&store, job, &track, outcome).await;

            // The pause, where the next save would be another request to
            // a service straight after this one.
            let gap = {
                let state = self.lock();
                (asked && !state.saves.waiting.is_empty() && !state.saves.gap.is_zero())
                    .then_some(state.saves.gap)
            };
            if let Some(gap) = gap {
                tokio::time::sleep(gap).await;
            }
        }
    }

    /// Asks the track's provider to save it and has the store check what
    /// came of it. Whatever a save that did not succeed left is removed.
    async fn save_one(
        &self,
        store: &Arc<Store>,
        track: &Track,
        mut unwanted: watch::Receiver<()>,
        limit: Duration,
    ) -> Outcome {
        let failed = |reason: String, asked: bool| Outcome::Failed {
            reason,
            asked,
            only_this: false,
        };
        let id = track.id.provider();
        let Some(provider) = self.providers.get(id) else {
            return failed(
                "None of the music sources here has this song.".into(),
                false,
            );
        };
        let name = provider.display_name();
        // A source that is off is asked nothing, saving included.
        if !self.on().contains(id) {
            return failed(format!("{name} is switched off."), false);
        }
        if !provider.capabilities().has(Capability::Saving) {
            return failed(format!("{name} cannot save songs to play offline."), false);
        }
        let target = {
            let (store, track) = (store.clone(), track.id.clone());
            match off_the_workers(move || store.target(&track)).await {
                Ok(Ok(target)) => target,
                Ok(Err(error)) => {
                    return failed(
                        format!("The folder for saved songs cannot be used: {error}."),
                        false,
                    );
                }
                Err(error) => return failed(error.to_string(), false),
            }
        };
        let options = {
            let state = self.lock();
            ResolveOptions {
                quality: state.settings.offline.quality,
                as_account: state.settings.playback.signed_in_streams,
                length: track.duration,
                ..ResolveOptions::default()
            }
        };
        tracing::debug!(track = %track.id, quality = ?options.quality, "saving a song");
        let answer = {
            let saving = provider.save(track, &target, &options);
            tokio::select! {
                biased;
                // Whoever took the save out of the queue let go of the
                // other end.
                _ = unwanted.changed() => None,
                answer = tokio::time::timeout(limit, saving) => Some(answer),
            }
            // The provider's work is dropped here, done or not, and with
            // it whatever program it ran.
        };
        let clear = || {
            let (store, target) = (store.clone(), target.clone());
            off_the_workers(move || store.clear(&target))
        };
        match answer {
            None => {
                let _ = clear().await;
                Outcome::GivenUp
            }
            Some(Err(_)) => {
                let _ = clear().await;
                failed("It took too long, and was given up.".into(), true)
            }
            Some(Ok(Err(error))) => {
                let _ = clear().await;
                Outcome::Failed {
                    // A song its source does not save: the next one may
                    // be saved as well as ever.
                    only_this: matches!(error, ProviderError::NotForSaving(_)),
                    reason: error.to_string(),
                    asked: true,
                }
            }
            Some(Ok(Ok(file))) => {
                let note = file.note.clone();
                let taken = {
                    let (store, track) = (store.clone(), track.clone());
                    off_the_workers(move || store.take_in(track, &target, &file)).await
                };
                match taken {
                    Ok(Ok(first)) => Outcome::Saved { first, note },
                    Ok(Err(Refused::Elsewhere)) => failed(
                        format!("{name} did not leave the song where it was told to."),
                        true,
                    ),
                    Ok(Err(Refused::Empty)) => {
                        failed(format!("{name} saved a file with nothing in it."), true)
                    }
                    Ok(Err(Refused::Unwritten(why))) => failed(why, true),
                    Err(error) => failed(error.to_string(), true),
                }
            }
        }
    }

    /// Takes note of how a save ended and tells listeners, unless the
    /// save was taken out of the queue meanwhile: then whoever did that
    /// has said what there is to say.
    async fn save_ended(&self, store: &Arc<Store>, job: u64, track: &Track, outcome: Outcome) {
        match outcome {
            Outcome::GivenUp => {}
            Outcome::Saved { first, note } => {
                let (wanted, tell) = {
                    let mut state = self.lock();
                    let saves = &mut state.saves;
                    let wanted = saves.is_current(job);
                    let mut tell = false;
                    if wanted {
                        saves.current = None;
                        saves.done += 1;
                        saves.failures_in_a_row.remove(track.id.provider());
                        tell = note.is_some() && !std::mem::replace(&mut saves.noted, true);
                    }
                    (wanted, tell)
                };
                if !wanted {
                    // Given up as it was being written down: it is not
                    // to be saved after all. Whoever looked in between
                    // saw it saved, so it is said once more that it is
                    // not.
                    let (store, id) = (store.clone(), track.id.clone());
                    let _ = off_the_workers(move || store.forget(&[id])).await;
                    self.save_changed([track.id.clone()], SaveState::No);
                    self.saves_changed();
                    return;
                }
                tracing::info!(track = %track.id, "saved a song for offline");
                if let Some(note) = note {
                    // The source's own words, which say nothing of an
                    // account: see `SavedFile::note`.
                    tracing::warn!(track = %track.id, note, "the song was saved, but not as asked");
                    // It is saved, and still the user is to hear this:
                    // it is why the file is not what was asked for.
                    if tell {
                        self.emit_error(format!(
                            "\u{201c}{}\u{201d} was saved for offline. {note}",
                            track.title
                        ));
                    }
                }
                self.save_changed([track.id.clone()], SaveState::Saved);
                self.saves_changed();
                self.saved_set_changed(std::slice::from_ref(&track.id));
                if first {
                    self.show_offline_source();
                }
            }
            Outcome::Failed {
                reason,
                asked,
                only_this,
            } => {
                let (tell, not_tried, why) = {
                    let mut state = self.lock();
                    let state = &mut *state;
                    if !state.saves.is_current(job) {
                        return;
                    }
                    let agreed = &state.settings.offline.agreed;
                    let saves = &mut state.saves;
                    saves.current = None;
                    let source = track.id.provider();
                    // What the rest of the source's songs is told, if they
                    // are not to be tried. A failure nobody was asked
                    // about is no sign of a source that refuses, but it is
                    // not about this one song either (the source is off,
                    // the folder cannot be used): trying the others would
                    // say the same of each, thousands of them maybe, with
                    // nothing to slow it down.
                    // A song the source said it does not save is neither:
                    // it is not counted, and the row of failures before
                    // it is not forgotten either.
                    let why = if only_this {
                        None
                    } else if asked {
                        let count = saves.failures_in_a_row.entry(source.clone()).or_default();
                        *count += 1;
                        (*count >= FAILURES_IN_A_ROW).then(|| NOT_TRIED.to_owned())
                    } else {
                        Some(reason.clone())
                    };
                    saves.failed.push(FailedSave {
                        track: track.clone(),
                        reason: reason.clone(),
                    });
                    let tell = !std::mem::replace(&mut saves.told, true);
                    // All but what waits for the user's answer, which was
                    // not to be tried yet anyway. Another source's songs
                    // go on: it has refused nothing.
                    let mut not_tried = Vec::new();
                    if let Some(why) = &why {
                        let (dropped, held): (VecDeque<Track>, VecDeque<Track>) =
                            std::mem::take(&mut saves.waiting)
                                .into_iter()
                                .partition(|track| {
                                    track.id.provider() == source
                                        && self.unanswered(source, agreed).is_none()
                                });
                        saves.waiting = held;
                        for track in dropped {
                            not_tried.push(track.id.clone());
                            saves.failed.push(FailedSave {
                                track,
                                reason: why.clone(),
                            });
                        }
                    }
                    saves.not_saved += 1 + not_tried.len();
                    (tell, not_tried, why)
                };
                tracing::warn!(track = %track.id, reason, "could not save a song for offline");
                self.save_changed([track.id.clone()], SaveState::Failed(reason.clone()));
                if let Some(why) = why {
                    self.save_changed(not_tried, SaveState::Failed(why));
                }
                if tell {
                    self.emit_error(format!(
                        "\u{201c}{}\u{201d} could not be saved for offline: {reason}",
                        track.title
                    ));
                }
                self.saves_changed();
            }
        }
    }

    /// The saved file of a track as a stream for the engine, if the
    /// track is saved and the file is there. A save whose file has gone
    /// is forgotten, and listeners hear of it.
    pub(super) async fn saved_stream(&self, track: &Track) -> Option<StreamDescriptor> {
        let store = self.offline.clone()?;
        // From memory first: most tracks are not saved, and need no
        // look at the disk.
        if !store.is_saved(&track.id) {
            return None;
        }
        let id = track.id.clone();
        let audio = off_the_workers(move || store.audio(&id)).await.ok()?;
        match audio {
            Audio::Here(url) => {
                tracing::debug!(track = %track.id, "playing from the saved file");
                let mut stream = StreamDescriptor::from_url(url);
                stream.duration = track.duration;
                Some(stream)
            }
            Audio::Gone => {
                tracing::info!(track = %track.id, "a saved song's file has gone; asking its source");
                self.save_changed([track.id.clone()], SaveState::No);
                if let Some(offline) = self.offline_source() {
                    self.emit(Event::SourceRefreshed(offline));
                }
                None
            }
            Audio::No => None,
        }
    }
}
