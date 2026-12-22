// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The App API: queries, commands and events.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_audio::{AudioEngine, AudioError, AudioEvent, EngineState};
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, LikeStatus, Page, Playlist, PlaylistId, ProviderId,
    SearchQuery, SearchResults, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Capability, Credentials, LibrarySection, LinkTarget, Playback, Provider,
    ProviderError, ResolveOptions, StreamDescriptor,
};
use tokio::sync::broadcast;

use crate::settings::{Appearance, General};
use crate::streams::{Kept, Streams};
use crate::{Queue, RepeatMode, Settings};

/// How long to wait for a service to say what to play after a track.
const RADIO_TIMEOUT: Duration = Duration::from_secs(30);

/// Why the core could not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// No provider with this id is registered.
    #[error("unknown provider {0}")]
    UnknownProvider(ProviderId),
    /// The provider reported a failure.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// The audio engine reported a failure.
    #[error(transparent)]
    Audio(#[from] AudioError),
    /// The provider wants to drive its own player, which is not built yet.
    #[error("{0} uses its own player, which azmusic does not support yet")]
    SessionPlaybackUnsupported(ProviderId),
    /// A link that no provider recognises.
    #[error("this link is not one azmusic can open")]
    UnknownLink,
}

/// A page of the catalogue the interface can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageRef {
    /// An album and its tracks.
    Album(AlbumId),
    /// An artist and what is on their page.
    Artist(ArtistId),
    /// A playlist and its tracks.
    Playlist(PlaylistId),
}

/// What the player is doing, as shown to the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlayerStatus {
    /// Nothing is loaded.
    #[default]
    Stopped,
    /// Finding or buffering the stream.
    Loading,
    /// Playing.
    Playing,
    /// Paused.
    Paused,
}

/// Everything a client needs to draw the player at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerSnapshot {
    /// Transport state.
    pub status: PlayerStatus,
    /// The current track.
    pub track: Option<Track>,
    /// Position in the current track.
    pub position: Duration,
    /// Length of the current track, when known.
    pub duration: Option<Duration>,
    /// Volume, 0.0 to 1.0.
    pub volume: f32,
    /// Playback speed, 1.0 is normal.
    pub speed: f32,
    /// Cursor position in the queue.
    pub queue_index: Option<usize>,
    /// Number of tracks in the queue.
    pub queue_len: usize,
    /// Repeat mode.
    pub repeat: RepeatMode,
    /// Whether the queue is shuffled.
    pub shuffle: bool,
}

/// A request to change something.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Replace the queue with `tracks` and start playing at `start`.
    PlayTracks {
        /// The new queue.
        tracks: Vec<Track>,
        /// Index of the track to start with.
        start: usize,
    },
    /// Add tracks to the end of the queue.
    Enqueue(Vec<Track>),
    /// Play this track after the current one.
    PlayNext(Track),
    /// Jump to a queue position.
    JumpTo(usize),
    /// Take the track at a queue position out of the queue. Removing the
    /// one that is playing moves on to the next, or stops at the end.
    RemoveFromQueue(usize),
    /// Move the track at one queue position to another.
    MoveInQueue {
        /// Where the track is.
        from: usize,
        /// Where it should end up.
        to: usize,
    },
    /// Stop and empty the queue.
    ClearQueue,
    /// Play this track, then tracks like it: the queue becomes the track
    /// followed by what [`Provider::radio`] suggests.
    StartRadio(Track),
    /// Open one of a service's web addresses. A link to a track starts a
    /// radio from it; the address is offered to each provider in turn
    /// ([`Provider::link_target`]).
    OpenLink(String),
    /// Resume.
    Play,
    /// Pause.
    Pause,
    /// Pause when playing, resume when paused.
    TogglePlayPause,
    /// Stop and clear the current track. The queue is kept.
    Stop,
    /// Next track.
    Next,
    /// Previous track.
    Previous,
    /// Seek within the current track.
    Seek(Duration),
    /// Set volume, 0.0 to 1.0.
    SetVolume(f32),
    /// Set playback speed.
    SetSpeed(f32),
    /// Set the repeat mode.
    SetRepeat(RepeatMode),
    /// Shuffle the queue, or put it back in order. Shuffling mixes what
    /// follows the current track; a queue started while it is on is
    /// shuffled too.
    SetShuffle(bool),
    /// Turn autoplay on or off: whether the queue carries on with similar
    /// tracks when it reaches its last one.
    SetAutoplay(bool),
    /// Find streams as the signed-in account, or as nobody. Streams found
    /// the other way are dropped, so the change holds from the next track
    /// to be loaded.
    SetSignedInStreams(bool),
    /// Change how the window and start-up behave. Listeners hear
    /// [`Event::SettingsChanged`], as for every setting.
    SetGeneral(General),
    /// Change the theme, the accent or the text size. The core only keeps
    /// these; the interface is what draws with them.
    SetAppearance(Appearance),
    /// Take up settings read from somewhere else, such as the application
    /// this one replaces: everything but the playback settings, which stay
    /// as they are.
    ImportSettings(Box<Settings>),
    /// Says whether a tray icon is on show. Sent by the tray, so the window
    /// knows whether hiding itself would leave the user a way back.
    SetTrayPresent(bool),
    /// Bring the window to the front. Sent by clients with no window of
    /// their own, such as MPRIS, the tray or a second launch; the interface
    /// hears it as [`Event::ShowWindowRequested`].
    ShowWindow,
    /// Hide the window when it is in front, and bring it to the front
    /// otherwise: what a click on the tray icon does. The interface hears
    /// it as [`Event::ToggleWindowRequested`].
    ToggleWindow,
    /// Bring the window to the front with the settings on show. The
    /// interface hears it as [`Event::ShowSettingsRequested`].
    ShowSettings,
    /// Close the application. The interface hears it as
    /// [`Event::QuitRequested`].
    Quit,
    /// Sign in to a provider. Listeners hear [`Event::AccountChanged`]; a
    /// failure is returned to whoever asked and to nobody else.
    SignIn {
        /// The provider to sign in to.
        provider: ProviderId,
        /// What the user brought to sign in with.
        credentials: Credentials,
    },
    /// Sign out of a provider and forget the saved sign-in.
    SignOut(ProviderId),
    /// Like a track, dislike it or clear its rating. Listeners hear
    /// [`Event::Rated`].
    Rate {
        /// The track.
        track: TrackId,
        /// Its new rating.
        status: LikeStatus,
    },
    /// Add tracks to the end of a playlist. Listeners hear
    /// [`Event::PlaylistChanged`].
    AddToPlaylist {
        /// The playlist.
        playlist: PlaylistId,
        /// What to add, in order.
        tracks: Vec<TrackId>,
    },
    /// Take tracks out of a playlist.
    RemoveFromPlaylist {
        /// The playlist.
        playlist: PlaylistId,
        /// What to take out.
        tracks: Vec<TrackId>,
    },
}

/// Something that changed, or that one client asked of another.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Status, track, volume, speed or repeat changed. Carries the new state.
    Player(Box<PlayerSnapshot>),
    /// Only the position moved. Sent often; kept separate so listeners that
    /// do not show a progress bar can ignore it cheaply.
    Position(Duration),
    /// The queue's contents or cursor changed.
    QueueChanged,
    /// A track could not be loaded or played, whoever asked for it. Shown
    /// to the user as a notification.
    Error(String),
    /// A client asked for the window to be brought to the front.
    ShowWindowRequested,
    /// Someone asked for a page of the catalogue to be shown, by opening a
    /// link to it. The interface answers by showing the page.
    OpenPageRequested(PageRef),
    /// A client asked for the window to be hidden if it is in front and
    /// brought to the front if it is not.
    ToggleWindowRequested,
    /// A client asked for the settings to be shown.
    ShowSettingsRequested,
    /// A client asked for the application to close.
    QuitRequested,
    /// A setting changed. Read the new values with [`App::settings`].
    SettingsChanged,
    /// A tray icon appeared (`true`) or went away.
    TrayChanged(bool),
    /// Someone signed in to or out of a provider, or its sign-in ran out.
    /// Read the new state with [`App::account`].
    AccountChanged(ProviderId),
    /// A track's rating changed. Sent after the service accepted it.
    Rated {
        /// The track.
        track: TrackId,
        /// Its rating now.
        status: LikeStatus,
    },
    /// Tracks were added to or taken out of a playlist.
    PlaylistChanged(PlaylistId),
}

/// Whether more tracks are being fetched for the end of the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Extension {
    /// Nothing is being fetched.
    Idle,
    /// A request is on its way.
    Fetching {
        /// The queue it is for ([`State::queue_epoch`]).
        epoch: u64,
        /// Move on to the first new track when it arrives, provided the
        /// cursor is still at this position.
        advance_from: Option<usize>,
        /// Playback ran out while waiting, and "loading" is being shown
        /// under this load generation ([`State::load_generation`]).
        waiting: Option<u64>,
    },
}

/// What to do once more tracks have arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Only add them.
    Nothing,
    /// Move on to the first of them; the current track is still playing.
    Advance,
    /// Move on to the first of them; nothing is playing meanwhile.
    AdvanceAndWait,
}

/// How long a track must stay the one to play before its stream is asked
/// for. Each skip through a queue would otherwise ask the service about a
/// track nobody stopped at, and a service takes many requests in a row
/// for a program at work, not a listener.
const LOAD_DELAY: Duration = Duration::from_millis(500);

/// How long the queue must stay as it is before the stream of the track
/// that follows is asked for. Reordering, shuffling and skipping each
/// change which track that is, several times in a second.
const AHEAD_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug)]
struct State {
    queue: Queue,
    status: PlayerStatus,
    position: Duration,
    duration: Option<Duration>,
    volume: f32,
    speed: f32,
    settings: Settings,
    tray_present: bool,
    /// Who is signed in to each provider, as last heard.
    accounts: HashMap<ProviderId, AuthState>,
    /// Counts replacements of the whole queue, so tracks fetched for one
    /// queue are not added to another.
    queue_epoch: u64,
    /// Counts attempts to load a track. Finding a stream takes seconds; an
    /// answer that arrives after something else was asked for is dropped.
    load_generation: u64,
    extension: Extension,
    /// Streams found a short while ago, to be used again.
    streams: Streams,
    /// Whether the engine was last handed a stream found earlier rather
    /// than just now. One of those may have stopped working since.
    reused_stream: bool,
    /// Counts the times the track that follows may have changed. Its
    /// stream is asked for only once the count has stopped moving.
    ahead_generation: u64,
    /// The waits before a stream is asked for: [`LOAD_DELAY`] and
    /// [`AHEAD_DELAY`], apart from in tests.
    load_delay: Duration,
    ahead_delay: Duration,
}

/// The application core. Cheap to clone; all clones share one state.
#[derive(Clone)]
pub struct App {
    providers: Arc<BTreeMap<ProviderId, Arc<dyn Provider>>>,
    engine: Arc<dyn AudioEngine>,
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<Event>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("providers", &self.providers.keys())
            .finish_non_exhaustive()
    }
}

impl App {
    /// Builds the core around a set of providers and an audio engine.
    pub fn new(
        providers: impl IntoIterator<Item = Arc<dyn Provider>>,
        engine: Arc<dyn AudioEngine>,
    ) -> Self {
        let providers = providers.into_iter().map(|p| (p.id().clone(), p)).collect();
        let (events, _) = broadcast::channel(256);
        let state = State {
            queue: Queue::new(),
            status: PlayerStatus::Stopped,
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
            speed: 1.0,
            settings: Settings::default(),
            tray_present: false,
            accounts: HashMap::new(),
            queue_epoch: 0,
            load_generation: 0,
            extension: Extension::Idle,
            streams: Streams::default(),
            reused_stream: false,
            ahead_generation: 0,
            load_delay: LOAD_DELAY,
            ahead_delay: AHEAD_DELAY,
        };
        Self {
            providers: Arc::new(providers),
            engine,
            state: Arc::new(Mutex::new(state)),
            events,
        }
    }

    /// Sets the waits before a stream is asked for. The tests that are not
    /// about them do without.
    #[cfg(test)]
    fn set_delays(&self, load: Duration, ahead: Duration) {
        let mut state = self.lock();
        state.load_delay = load;
        state.ahead_delay = ahead;
    }

    /// Takes up the settings from an earlier session: remembers them and
    /// sets the volume and speed they hold. Call once at start-up, before
    /// any client listens; no events are sent.
    pub fn restore(&self, settings: Settings) {
        let settings = settings.sanitised();
        let (volume, speed) = (settings.playback.volume, settings.playback.speed);
        if let Err(error) = self.engine.set_volume(volume) {
            tracing::warn!(%error, "could not restore the volume");
        }
        if let Err(error) = self.engine.set_speed(speed) {
            tracing::warn!(%error, "could not restore the playback speed");
        }
        let mut state = self.lock();
        state.volume = volume;
        state.speed = speed;
        state.settings = settings;
    }

    /// Changes settings that only have to be kept, and tells listeners if
    /// anything is different afterwards.
    fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let changed = {
            let mut state = self.lock();
            let mut settings = state.settings.clone();
            change(&mut settings);
            let settings = settings.sanitised();
            let changed = settings != state.settings;
            state.settings = settings;
            changed
        };
        if changed {
            self.emit(Event::SettingsChanged);
        }
    }

    /// The settings as they stand.
    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// Whether a tray icon is on show.
    pub fn tray_present(&self) -> bool {
        self.lock().tray_present
    }

    /// Starts the task that feeds audio engine events into the core. Call
    /// once, from inside a Tokio runtime.
    pub fn spawn_engine_listener(&self) -> tokio::task::JoinHandle<()> {
        let app = self.clone();
        let mut audio = self.engine.subscribe();
        tokio::spawn(async move {
            loop {
                match audio.recv().await {
                    Ok(event) => app.on_audio_event(event).await,
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "fell behind on audio events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    /// The ids and display names of the registered providers.
    pub fn providers(&self) -> Vec<(ProviderId, String)> {
        self.providers
            .iter()
            .map(|(id, p)| (id.clone(), p.display_name().to_owned()))
            .collect()
    }

    /// A new receiver of core events.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// The player's current state.
    pub fn snapshot(&self) -> PlayerSnapshot {
        Self::snapshot_of(&self.lock())
    }

    /// The queue's tracks, in order.
    pub fn queue(&self) -> Vec<Track> {
        self.lock().queue.tracks().to_vec()
    }

    /// Whether a provider can do something. `false` for a provider that
    /// is not registered.
    pub fn can(&self, provider: &ProviderId, capability: Capability) -> bool {
        self.providers
            .get(provider)
            .is_some_and(|provider| provider.capabilities().has(capability))
    }

    /// Who is signed in to a provider, as last heard. Nobody, until
    /// [`App::refresh_accounts`] has asked.
    pub fn account(&self, provider: &ProviderId) -> AuthState {
        self.lock()
            .accounts
            .get(provider)
            .cloned()
            .unwrap_or(AuthState::SignedOut)
    }

    /// Asks every provider that has accounts who is signed in, which is
    /// also when a sign-in kept from an earlier run is taken up. Listeners
    /// hear [`Event::AccountChanged`] for each one that changed. Call at
    /// start-up, from a task: a provider may need the network to answer.
    pub async fn refresh_accounts(&self) {
        for (id, provider) in self.providers.iter() {
            if provider.capabilities().has(Capability::Auth) {
                let state = provider.auth_state().await;
                self.set_account(id, state);
            }
        }
    }

    fn set_account(&self, provider: &ProviderId, account: AuthState) {
        let changed = {
            let mut state = self.lock();
            let before = state.accounts.insert(provider.clone(), account.clone());
            before.unwrap_or(AuthState::SignedOut) != account
        };
        if changed {
            self.emit(Event::AccountChanged(provider.clone()));
        }
    }

    /// Passes a provider's answer on, taking note when it says the sign-in
    /// has run out: the account is then shown as expired everywhere.
    fn heard<T>(
        &self,
        provider: &ProviderId,
        answer: Result<T, ProviderError>,
    ) -> Result<T, CoreError> {
        if matches!(answer, Err(ProviderError::AuthExpired)) {
            self.set_account(provider, AuthState::Expired);
        }
        Ok(answer?)
    }

    /// Like [`Self::heard`], for a change the user asked for from a menu
    /// or a button: a failure is also sent as [`Event::Error`], so it
    /// shows in the window whoever asked.
    fn told<T>(
        &self,
        provider: &ProviderId,
        answer: Result<T, ProviderError>,
    ) -> Result<T, CoreError> {
        if let Err(error) = &answer {
            self.emit(Event::Error(error.to_string()));
        }
        self.heard(provider, answer)
    }

    /// Searches one provider.
    pub async fn search(
        &self,
        provider: &ProviderId,
        query: &SearchQuery,
    ) -> Result<SearchResults, CoreError> {
        let answer = self.provider(provider)?.search(query).await;
        self.heard(provider, answer)
    }

    /// A provider's home page.
    pub async fn home(&self, provider: &ProviderId) -> Result<Page, CoreError> {
        let answer = self.provider(provider)?.home().await;
        self.heard(provider, answer)
    }

    /// A provider's explore page.
    pub async fn explore(&self, provider: &ProviderId) -> Result<Page, CoreError> {
        let answer = self.provider(provider)?.explore().await;
        self.heard(provider, answer)
    }

    /// One part of the signed-in user's library.
    pub async fn library(
        &self,
        provider: &ProviderId,
        section: LibrarySection,
    ) -> Result<Vec<Item>, CoreError> {
        let answer = self.provider(provider)?.library(section).await;
        self.heard(provider, answer)
    }

    /// An album and its tracks.
    pub async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>), CoreError> {
        let answer = self.provider(id.provider())?.album(id).await;
        self.heard(id.provider(), answer)
    }

    /// An artist and the shelves on their page.
    pub async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page), CoreError> {
        let answer = self.provider(id.provider())?.artist(id).await;
        self.heard(id.provider(), answer)
    }

    /// A playlist and its tracks.
    pub async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>), CoreError> {
        let answer = self.provider(id.provider())?.playlist(id).await;
        self.heard(id.provider(), answer)
    }

    /// Carries out a command.
    pub async fn dispatch(&self, command: Command) -> Result<(), CoreError> {
        match command {
            Command::PlayTracks { tracks, start } => {
                {
                    let mut state = self.lock();
                    state.queue.replace(tracks, start);
                    state.queue_epoch += 1;
                }
                self.emit(Event::QueueChanged);
                self.load_current(true).await
            }
            Command::Enqueue(tracks) => {
                self.lock().queue.append(tracks);
                self.emit(Event::QueueChanged);
                self.prepare_next();
                Ok(())
            }
            Command::PlayNext(track) => {
                self.lock().queue.play_next(track);
                self.emit(Event::QueueChanged);
                self.prepare_next();
                Ok(())
            }
            Command::JumpTo(index) => {
                let found = self.lock().queue.jump(index).is_some();
                if found {
                    self.emit(Event::QueueChanged);
                    self.load_current(true).await
                } else {
                    Ok(())
                }
            }
            Command::RemoveFromQueue(index) => self.remove_from_queue(index).await,
            Command::MoveInQueue { from, to } => {
                if self.lock().queue.move_track(from, to) {
                    self.queue_reordered();
                }
                Ok(())
            }
            Command::SetShuffle(shuffle) => {
                let changed = {
                    let mut state = self.lock();
                    let changed = state.queue.shuffled() != shuffle;
                    state.queue.set_shuffled(shuffle);
                    changed
                };
                if changed {
                    self.queue_reordered();
                }
                Ok(())
            }
            Command::ClearQueue => {
                {
                    let mut state = self.lock();
                    state.queue.clear();
                    state.queue_epoch += 1;
                    // Drops a track that is still being found.
                    state.load_generation += 1;
                    state.status = PlayerStatus::Stopped;
                }
                self.emit(Event::QueueChanged);
                self.emit_player();
                Ok(self.engine.stop()?)
            }
            Command::StartRadio(track) => self.start_radio(track).await,
            Command::OpenLink(link) => {
                let result = self.open_link(&link).await;
                if let Err(error) = &result {
                    self.emit(Event::Error(error.to_string()));
                }
                result
            }
            Command::Play => Ok(self.engine.play()?),
            Command::Pause => Ok(self.engine.pause()?),
            Command::TogglePlayPause => {
                let status = self.lock().status;
                match status {
                    PlayerStatus::Playing | PlayerStatus::Loading => Ok(self.engine.pause()?),
                    PlayerStatus::Paused => Ok(self.engine.play()?),
                    // Nothing loaded: start the queue if there is one.
                    PlayerStatus::Stopped => self.load_current(true).await,
                }
            }
            Command::Stop => {
                {
                    let mut state = self.lock();
                    // Drops a track that is still being found, which would
                    // otherwise start playing after the stop.
                    state.load_generation += 1;
                    state.status = PlayerStatus::Stopped;
                }
                self.emit_player();
                Ok(self.engine.stop()?)
            }
            Command::Next => {
                let moved = self.lock().queue.skip_next().is_some();
                if !moved {
                    // At the end: with autoplay, move on once more arrives.
                    self.request_extension(false, Then::Advance);
                }
                self.after_cursor_move(moved).await
            }
            Command::Previous => {
                // Like most players: go back to the start of the track first,
                // and to the previous track only when already near the start.
                let restart = self.lock().position > Duration::from_secs(3);
                if restart {
                    return Ok(self.engine.seek(Duration::ZERO)?);
                }
                let moved = self.lock().queue.skip_previous().is_some();
                self.after_cursor_move(moved).await
            }
            Command::Seek(position) => Ok(self.engine.seek(position)?),
            Command::SetVolume(volume) => {
                self.engine.set_volume(volume)?;
                {
                    let mut state = self.lock();
                    state.volume = volume.clamp(0.0, 1.0);
                    state.settings.playback.volume = state.volume;
                }
                self.emit_player();
                self.emit(Event::SettingsChanged);
                Ok(())
            }
            Command::SetSpeed(speed) => {
                self.engine.set_speed(speed)?;
                {
                    let mut state = self.lock();
                    state.speed = speed;
                    state.settings.playback.speed = speed;
                }
                self.emit_player();
                self.emit(Event::SettingsChanged);
                Ok(())
            }
            Command::SetRepeat(repeat) => {
                self.lock().queue.set_repeat(repeat);
                self.emit_player();
                // Back to playing the queue once: autoplay applies again.
                self.request_extension(false, Then::Nothing);
                // Repeating the queue makes its first track follow its last.
                self.prepare_next();
                Ok(())
            }
            Command::SetAutoplay(autoplay) => {
                self.lock().settings.playback.autoplay = autoplay;
                self.emit(Event::SettingsChanged);
                self.request_extension(false, Then::Nothing);
                Ok(())
            }
            Command::SetSignedInStreams(on) => {
                let changed = {
                    let mut state = self.lock();
                    let changed = state.settings.playback.signed_in_streams != on;
                    state.settings.playback.signed_in_streams = on;
                    if changed {
                        state.streams.clear();
                    }
                    changed
                };
                if changed {
                    self.emit(Event::SettingsChanged);
                    self.prepare_next();
                }
                Ok(())
            }
            Command::SetGeneral(general) => {
                self.change_settings(|settings| settings.general = general);
                Ok(())
            }
            Command::SetAppearance(appearance) => {
                self.change_settings(|settings| settings.appearance = appearance);
                Ok(())
            }
            Command::ImportSettings(imported) => {
                self.change_settings(|settings| {
                    let playback = settings.playback.clone();
                    *settings = *imported;
                    settings.playback = playback;
                });
                Ok(())
            }
            Command::ShowSettings => {
                self.emit(Event::ShowSettingsRequested);
                Ok(())
            }
            Command::SetTrayPresent(present) => {
                self.lock().tray_present = present;
                self.emit(Event::TrayChanged(present));
                Ok(())
            }
            Command::ShowWindow => {
                self.emit(Event::ShowWindowRequested);
                Ok(())
            }
            Command::ToggleWindow => {
                self.emit(Event::ToggleWindowRequested);
                Ok(())
            }
            Command::Quit => {
                self.emit(Event::QuitRequested);
                Ok(())
            }
            Command::SignIn {
                provider,
                credentials,
            } => {
                let account: Account = self.provider(&provider)?.sign_in(credentials).await?;
                self.set_account(&provider, AuthState::SignedIn(account));
                Ok(())
            }
            Command::SignOut(provider) => {
                let outcome = self.provider(&provider)?.sign_out().await;
                // Whatever went wrong, nobody is signed in any more unless
                // the provider says otherwise.
                let now = self.provider(&provider)?.auth_state().await;
                self.set_account(&provider, now);
                Ok(outcome?)
            }
            Command::Rate { track, status } => {
                let answer = self.provider(track.provider())?.rate(&track, status).await;
                self.told(track.provider(), answer)?;
                let playing = {
                    let mut state = self.lock();
                    let current = state.queue.current().map(|current| current.id.clone());
                    state.queue.set_like(&track, status) && current.as_ref() == Some(&track)
                };
                if playing {
                    self.emit_player();
                }
                self.emit(Event::Rated { track, status });
                Ok(())
            }
            Command::AddToPlaylist { playlist, tracks } => {
                let provider = self.provider(playlist.provider())?;
                let answer = provider.playlist_add(&playlist, &tracks).await;
                self.told(playlist.provider(), answer)?;
                self.emit(Event::PlaylistChanged(playlist));
                Ok(())
            }
            Command::RemoveFromPlaylist { playlist, tracks } => {
                let provider = self.provider(playlist.provider())?;
                let answer = provider.playlist_remove(&playlist, &tracks).await;
                self.told(playlist.provider(), answer)?;
                self.emit(Event::PlaylistChanged(playlist));
                Ok(())
            }
        }
    }

    /// Feeds one audio engine event into the core. Called by the listener
    /// task; public so tests can drive the core deterministically.
    pub async fn on_audio_event(&self, event: AudioEvent) {
        match event {
            AudioEvent::State(engine_state) => {
                {
                    let mut state = self.lock();
                    // While a track is being resolved the engine is idle, but
                    // the user should keep seeing "loading".
                    if engine_state == EngineState::Idle && state.status == PlayerStatus::Loading {
                        return;
                    }
                    state.status = match engine_state {
                        EngineState::Idle => PlayerStatus::Stopped,
                        EngineState::Buffering => PlayerStatus::Loading,
                        EngineState::Playing => PlayerStatus::Playing,
                        EngineState::Paused => PlayerStatus::Paused,
                    };
                }
                self.emit_player();
            }
            AudioEvent::Position(position) => {
                {
                    let mut state = self.lock();
                    // A position still on its way from the track before
                    // would show under the one being loaded.
                    if state.status == PlayerStatus::Loading {
                        return;
                    }
                    state.position = position;
                }
                self.emit(Event::Position(position));
            }
            AudioEvent::Duration(duration) => {
                self.lock().duration = Some(duration);
                self.emit_player();
            }
            AudioEvent::Finished => {
                let moved = self.lock().queue.advance().is_some();
                if moved {
                    // A failure has already been reported by `load_current`.
                    let _ = self.after_cursor_move(true).await;
                } else if self.request_extension(false, Then::AdvanceAndWait) {
                    // More tracks are on their way; "loading" is shown
                    // until they arrive.
                    self.emit_player();
                }
            }
            AudioEvent::Failed(error) => {
                // A stream found earlier can stop working before the time
                // it gave. If one failed to open, look for the track afresh
                // once before giving up.
                let again = {
                    let mut state = self.lock();
                    let stale = state.reused_stream
                        && state.status != PlayerStatus::Stopped
                        && state.position < Duration::from_secs(1);
                    state.reused_stream = false;
                    let current = state.queue.current().map(|track| track.id.clone());
                    match current {
                        Some(id) if stale => {
                            state.streams.forget(&id);
                            Some(state.status != PlayerStatus::Paused)
                        }
                        _ => None,
                    }
                };
                if let Some(play) = again {
                    tracing::info!(%error, "a stream found earlier no longer works; looking again");
                    // A failure has already been reported by `load_current`.
                    let _ = self.load_current(play).await;
                    return;
                }
                self.lock().status = PlayerStatus::Stopped;
                self.emit_player();
                self.emit(Event::Error(error.to_string()));
            }
        }
    }

    fn show_page(&self, page: PageRef) -> Result<(), CoreError> {
        self.emit(Event::OpenPageRequested(page));
        Ok(())
    }

    /// Tells everyone the queue's order changed under the track that is
    /// playing, which carries on.
    fn queue_reordered(&self) {
        self.emit(Event::QueueChanged);
        // The position in the queue, and whether shuffle is on, are in the
        // snapshot.
        self.emit_player();
        // The current track may now be the last, or have another after it.
        self.request_extension(false, Then::Nothing);
        self.prepare_next();
    }

    async fn after_cursor_move(&self, moved: bool) -> Result<(), CoreError> {
        if moved {
            self.emit(Event::QueueChanged);
            self.load_current(true).await
        } else {
            Ok(())
        }
    }

    /// Resolves the track under the cursor and hands it to the engine.
    ///
    /// A failure is returned to the caller and also sent as an
    /// [`Event::Error`], so the window shows it whichever client asked: a
    /// media key pressed through MPRIS has nowhere else to report it.
    ///
    /// Finding the stream can take seconds. If something else is asked for
    /// meanwhile (another track, a stop, an emptied queue), the answer is
    /// dropped rather than played over what the user chose since.
    async fn load_current(&self, autoplay: bool) -> Result<(), CoreError> {
        let (track, generation) = {
            let mut state = self.lock();
            let Some(track) = state.queue.current().cloned() else {
                return Ok(());
            };
            state.load_generation += 1;
            state.status = PlayerStatus::Loading;
            state.position = Duration::ZERO;
            state.duration = track.duration;
            (track, state.load_generation)
        };
        self.emit_player();
        // The track before must not play on under the new one's name while
        // the new one is found. A failure here changes nothing: the new
        // stream replaces whatever is loaded.
        let _ = self.engine.stop();
        // If this is the last track, find what follows while it loads.
        self.request_extension(false, Then::Nothing);

        // A stream that is not at hand is asked for only once the track
        // has stayed the one to play for a moment: someone skipping through
        // the queue stops at one track, and that is the one to ask about.
        let wait = {
            let state = self.lock();
            let at_hand = state.streams.has(&track.id, track.duration);
            (!at_hand && !state.load_delay.is_zero()).then_some(state.load_delay)
        };
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
            if self.lock().load_generation != generation {
                return Ok(());
            }
        }

        let found = self.stream_for(&track).await;
        if self.lock().load_generation != generation {
            return Ok(());
        }
        let result = found.and_then(|(stream, reused)| {
            self.engine.load(&stream, autoplay)?;
            Ok(reused)
        });
        match result {
            Ok(reused) => {
                self.lock().reused_stream = reused;
                // Now that this track has its stream, find the next one's.
                self.prepare_next();
                Ok(())
            }
            Err(error) => {
                self.lock().status = PlayerStatus::Stopped;
                self.emit_player();
                self.emit(Event::Error(error.to_string()));
                Err(error)
            }
        }
    }

    /// The stream for a track, and whether it was found earlier rather than
    /// just now. A stream found a short while ago is used again; otherwise
    /// the provider is asked, once however many callers are waiting.
    async fn stream_for(&self, track: &Track) -> Result<(StreamDescriptor, bool), CoreError> {
        let place = self.lock().streams.place(&track.id, track.duration);
        let reused = place.initialized();
        let kept = place
            .get_or_try_init(|| async { self.resolve(track).await.map(Kept::new) })
            .await?;
        Ok((kept.stream.clone(), reused))
    }

    /// Finds the stream of the track that would follow the current one,
    /// while there is time. Moving on is then as quick as opening it.
    ///
    /// Nothing is reported if this fails: the track is looked for again
    /// when it is its turn, and that failure is the one worth showing.
    ///
    /// Only ever the one track that follows, and only once the queue has
    /// been left alone for [`AHEAD_DELAY`]: each call puts off the ones
    /// before it, so a burst of changes asks the service once, about the
    /// track that follows when the burst is over.
    fn prepare_next(&self) {
        let (generation, wait) = {
            let mut state = self.lock();
            state.ahead_generation += 1;
            (state.ahead_generation, state.ahead_delay)
        };
        let app = self.clone();
        tokio::spawn(async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let next = {
                let state = app.lock();
                if state.ahead_generation != generation || state.status == PlayerStatus::Stopped {
                    return;
                }
                match state.queue.upcoming() {
                    Some(track) if !state.streams.has(&track.id, track.duration) => track.clone(),
                    _ => return,
                }
            };
            if let Err(error) = app.stream_for(&next).await {
                tracing::debug!(track = %next.id, %error, "could not find the next stream ahead of time");
            }
        });
    }

    async fn resolve(&self, track: &Track) -> Result<StreamDescriptor, CoreError> {
        let provider = self.provider(track.id.provider())?;
        let options = ResolveOptions {
            as_account: self.lock().settings.playback.signed_in_streams,
            ..ResolveOptions::default()
        };
        match provider.playback(&track.id, &options).await? {
            Playback::Stream(stream) => Ok(stream),
            Playback::Session(_) => Err(CoreError::SessionPlaybackUnsupported(
                track.id.provider().clone(),
            )),
        }
    }

    async fn remove_from_queue(&self, index: usize) -> Result<(), CoreError> {
        /// What removing a track means for playback.
        enum After {
            /// Another track, or none, was removed: carry on.
            Nothing,
            /// The current track went and the next slid into its place.
            LoadNext { play: bool },
            /// The current track went and it was the last.
            Stop,
        }
        let after = {
            let mut state = self.lock();
            let was_current = state.queue.current_index() == Some(index);
            if state.queue.remove(index).is_none() {
                return Ok(());
            }
            if !was_current || state.status == PlayerStatus::Stopped {
                After::Nothing
            } else if index < state.queue.len() {
                After::LoadNext {
                    play: state.status != PlayerStatus::Paused,
                }
            } else {
                state.load_generation += 1;
                state.status = PlayerStatus::Stopped;
                After::Stop
            }
        };
        self.emit(Event::QueueChanged);
        match after {
            After::Nothing => {
                // The count in the snapshot changed.
                self.emit_player();
                // The last track may now be the current one.
                self.request_extension(false, Then::Nothing);
                // And another track may now follow it.
                self.prepare_next();
                Ok(())
            }
            After::LoadNext { play } => self.load_current(play).await,
            After::Stop => {
                self.emit_player();
                Ok(self.engine.stop()?)
            }
        }
    }

    /// Plays `track` and fills the queue behind it with tracks like it.
    async fn start_radio(&self, track: Track) -> Result<(), CoreError> {
        {
            let mut state = self.lock();
            state.queue.replace(vec![track], 0);
            state.queue_epoch += 1;
        }
        self.emit(Event::QueueChanged);
        // Asked for outright, so it does not depend on autoplay being on.
        self.request_extension(true, Then::Nothing);
        self.load_current(true).await
    }

    async fn open_link(&self, link: &str) -> Result<(), CoreError> {
        let target = self
            .providers
            .values()
            .find_map(|provider| provider.link_target(link))
            .ok_or(CoreError::UnknownLink)?;
        match target {
            LinkTarget::Track(id) => {
                let track = self.provider(id.provider())?.track(&id).await?;
                // `start_radio` reports its own failures.
                let _ = self.start_radio(track).await;
                Ok(())
            }
            // A page is the interface's to load and show. Nothing plays:
            // a link to an album is a wish to look at it.
            LinkTarget::Album(id) => self.show_page(PageRef::Album(id)),
            LinkTarget::Artist(id) => self.show_page(PageRef::Artist(id)),
            LinkTarget::Playlist(id) => self.show_page(PageRef::Playlist(id)),
        }
    }

    /// Starts fetching tracks to follow the last one in the queue, if that
    /// is called for: the cursor is on the last track, and either `force`
    /// is set or autoplay is on and the queue is not repeating. Returns
    /// whether more tracks are now on their way.
    ///
    /// The fetch runs in its own task, so neither playback nor the audio
    /// event listener waits for the service.
    fn request_extension(&self, force: bool, then: Then) -> bool {
        let (seed, epoch) = {
            let mut state = self.lock();
            let state = &mut *state;
            let Some(cursor) = state.queue.current_index() else {
                return false;
            };
            let fetching = matches!(
                state.extension,
                Extension::Fetching { epoch, .. } if epoch == state.queue_epoch
            );
            if !fetching {
                let wanted = force
                    || (state.settings.playback.autoplay
                        && state.queue.repeat() == RepeatMode::Off);
                let Some(seed) = state.queue.tracks().last() else {
                    return false;
                };
                let offered = self
                    .providers
                    .get(seed.id.provider())
                    .is_some_and(|provider| provider.capabilities().has(Capability::Radio));
                if !wanted || !offered || cursor + 1 != state.queue.len() {
                    return false;
                }
                // The fetch needs a runtime to run on.
                if tokio::runtime::Handle::try_current().is_err() {
                    return false;
                }
                state.extension = Extension::Fetching {
                    epoch: state.queue_epoch,
                    advance_from: None,
                    waiting: None,
                };
            }
            if let Extension::Fetching {
                advance_from,
                waiting,
                ..
            } = &mut state.extension
            {
                if then != Then::Nothing {
                    advance_from.get_or_insert(cursor);
                }
                if then == Then::AdvanceAndWait {
                    state.load_generation += 1;
                    state.status = PlayerStatus::Loading;
                    *waiting = Some(state.load_generation);
                }
            }
            if fetching {
                return true;
            }
            let Some(seed) = state.queue.tracks().last().cloned() else {
                return false;
            };
            (seed, state.queue_epoch)
        };
        let app = self.clone();
        tokio::spawn(async move { app.extend_queue(seed, epoch).await });
        true
    }

    /// Fetches the tracks that follow `seed` and adds the ones the queue
    /// does not hold yet. The other half of [`App::request_extension`].
    async fn extend_queue(&self, seed: Track, epoch: u64) {
        let fetched: Result<Vec<Track>, CoreError> = match self.provider(seed.id.provider()) {
            Ok(provider) => {
                match tokio::time::timeout(RADIO_TIMEOUT, provider.radio(&seed.id)).await {
                    Ok(tracks) => tracks.map_err(CoreError::from),
                    Err(_) => Err(ProviderError::Network(
                        "the service took too long to say what to play next".into(),
                    )
                    .into()),
                }
            }
            Err(error) => Err(error),
        };

        let (added, advance, gave_up) = {
            let mut state = self.lock();
            let state = &mut *state;
            let Extension::Fetching {
                epoch: fetching,
                advance_from,
                waiting,
            } = state.extension
            else {
                return;
            };
            // The queue was replaced, and this answer is for the old one.
            if fetching != epoch {
                return;
            }
            state.extension = Extension::Idle;
            if state.queue_epoch != epoch {
                return;
            }
            let mut known: HashSet<TrackId> =
                state.queue.tracks().iter().map(|t| t.id.clone()).collect();
            let fresh: Vec<Track> = fetched
                .as_ref()
                .map(|tracks| {
                    tracks
                        .iter()
                        .filter(|track| known.insert(track.id.clone()))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let added = fresh.len();
            state.queue.append(fresh);

            let advance = added > 0
                && advance_from.is_some()
                && advance_from == state.queue.current_index()
                && state.queue.skip_next().is_some();
            // Playback stopped to wait for this, and nothing came.
            let gave_up = !advance && waiting == Some(state.load_generation);
            if gave_up {
                state.status = PlayerStatus::Stopped;
            }
            (added, advance, gave_up)
        };

        if let Err(error) = &fetched {
            tracing::warn!(seed = %seed.id, %error, "could not find tracks to play next");
        }
        if added > 0 {
            self.emit(Event::QueueChanged);
            self.emit_player();
        }
        if advance {
            // A failure has already been reported by `load_current`.
            let _ = self.load_current(true).await;
        } else if added > 0 {
            self.prepare_next();
        } else if gave_up {
            self.emit_player();
            if let Err(error) = &fetched {
                self.emit(Event::Error(format!(
                    "could not find more to play: {error}"
                )));
            }
        }
    }

    fn provider(&self, id: &ProviderId) -> Result<&Arc<dyn Provider>, CoreError> {
        self.providers
            .get(id)
            .ok_or_else(|| CoreError::UnknownProvider(id.clone()))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // State is plain data and every update is a single assignment, so a
        // poisoned lock is still consistent.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot_of(state: &State) -> PlayerSnapshot {
        // With nothing loaded there is no track, and so no position in it
        // and no length of it, whatever the last one left behind.
        let stopped = state.status == PlayerStatus::Stopped;
        PlayerSnapshot {
            status: state.status,
            track: if stopped {
                None
            } else {
                state.queue.current().cloned()
            },
            position: if stopped {
                Duration::ZERO
            } else {
                state.position
            },
            duration: if stopped { None } else { state.duration },
            volume: state.volume,
            speed: state.speed,
            queue_index: state.queue.current_index(),
            queue_len: state.queue.len(),
            repeat: state.queue.repeat(),
            shuffle: state.queue.shuffled(),
        }
    }

    fn emit_player(&self) {
        let snapshot = self.snapshot();
        self.emit(Event::Player(Box::new(snapshot)));
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }
}

#[cfg(test)]
mod tests {
    use azmusic_audio::NullEngine;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    struct Fixture {
        app: App,
        engine: Arc<NullEngine>,
        tracks: Vec<Track>,
        audio: broadcast::Receiver<AudioEvent>,
        /// The tracks whose stream the provider was asked for, in order.
        /// Only the awkward provider keeps this.
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Fixture {
        fn new() -> Self {
            let provider = FakeProvider::new();
            let tracks = provider.tracks().to_vec();
            let engine = Arc::new(NullEngine::new());
            let audio = engine.subscribe();
            let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
            app.set_delays(Duration::ZERO, Duration::ZERO);
            // Most tests are about a queue that ends where it ends; the
            // ones about autoplay switch it on.
            let mut settings = Settings::default();
            settings.playback.autoplay = false;
            app.restore(settings);
            Self {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().expect("not poisoned").clone()
        }

        /// Delivers pending engine events to the core, as the listener task
        /// would, until none are left.
        async fn pump(&mut self) {
            while let Ok(event) = self.audio.try_recv() {
                self.app.on_audio_event(event).await;
            }
        }

        async fn send(&mut self, command: Command) {
            self.app.dispatch(command).await.expect("command succeeds");
            self.pump().await;
        }

        /// Lets background work finish, such as fetching more tracks for
        /// the end of the queue, then delivers what it caused.
        async fn settle(&mut self) {
            for _ in 0..8 {
                tokio::task::yield_now().await;
            }
            self.pump().await;
        }

        fn queue_ids(&self) -> Vec<String> {
            self.app
                .queue()
                .iter()
                .map(|t| t.id.raw().to_owned())
                .collect()
        }

        fn playing(&self) -> Option<String> {
            self.app.snapshot().track.map(|t| t.id.raw().to_owned())
        }
    }

    /// The fake catalogue, with answers that can be held back or refused.
    struct Awkward {
        inner: FakeProvider,
        /// Finding this track's stream waits for `gate`.
        slow: Option<TrackId>,
        gate: Arc<tokio::sync::Notify>,
        radio_fails: bool,
        asked: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Provider for Awkward {
        fn id(&self) -> &ProviderId {
            self.inner.id()
        }

        fn display_name(&self) -> &str {
            "Awkward"
        }

        fn capabilities(&self) -> azmusic_provider::Capabilities {
            self.inner.capabilities()
        }

        async fn playback(
            &self,
            track: &TrackId,
            options: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            let how = if options.as_account { "+account" } else { "" };
            self.asked
                .lock()
                .expect("not poisoned")
                .push(format!("{}{how}", track.raw()));
            if self.slow.as_ref() == Some(track) {
                self.gate.notified().await;
            }
            self.inner.playback(track, options).await
        }

        async fn radio(&self, seed: &TrackId) -> azmusic_provider::Result<Vec<Track>> {
            if self.radio_fails {
                return Err(ProviderError::Network("no connection".into()));
            }
            self.inner.radio(seed).await
        }
    }

    impl Fixture {
        fn awkward(slow: Option<usize>, radio_fails: bool) -> (Self, Arc<tokio::sync::Notify>) {
            let inner = FakeProvider::new();
            let tracks = inner.tracks().to_vec();
            let gate = Arc::new(tokio::sync::Notify::new());
            let asked = Arc::<Mutex<Vec<String>>>::default();
            let provider = Awkward {
                asked: asked.clone(),
                inner,
                slow: slow.map(|index| tracks[index].id.clone()),
                gate: gate.clone(),
                radio_fails,
            };
            let engine = Arc::new(NullEngine::new());
            let audio = engine.subscribe();
            let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
            app.set_delays(Duration::ZERO, Duration::ZERO);
            let mut settings = Settings::default();
            settings.playback.autoplay = false;
            app.restore(settings);
            let fixture = Self {
                app,
                engine,
                tracks,
                audio,
                asked,
            };
            (fixture, gate)
        }
    }

    #[tokio::test]
    async fn search_then_play_reaches_the_engine() {
        let mut fx = Fixture::new();
        let provider = fx.tracks[0].id.provider().clone();
        let results = fx
            .app
            .search(&provider, &SearchQuery::new("lantern"))
            .await
            .expect("search works");
        let found: Vec<Track> = results.tracks().cloned().collect();
        assert_eq!(found.len(), 2);

        fx.send(Command::PlayTracks {
            tracks: found.clone(),
            start: 0,
        })
        .await;

        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.status, PlayerStatus::Playing);
        assert_eq!(snapshot.track.as_ref().map(|t| &t.id), Some(&found[0].id));
        assert_eq!(
            fx.engine.loaded_url(),
            Some(format!("fake://{}", found[0].id.raw()))
        );
    }

    #[tokio::test]
    async fn advances_when_a_track_finishes_and_stops_at_the_end() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks {
            tracks: tracks.clone(),
            start: 0,
        })
        .await;

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(
            fx.app.snapshot().track.map(|t| t.id),
            Some(tracks[1].id.clone())
        );
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.app.snapshot().track, None);
    }

    #[tokio::test]
    async fn toggle_pauses_and_resumes() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::TogglePlayPause).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
        fx.send(Command::TogglePlayPause).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    }

    #[tokio::test]
    async fn previous_restarts_the_track_when_past_three_seconds() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 1 }).await;

        fx.send(Command::Seek(Duration::from_secs(30))).await;
        fx.send(Command::Previous).await;
        assert_eq!(
            fx.app.snapshot().queue_index,
            Some(1),
            "restarted, did not go back"
        );
        assert_eq!(fx.app.snapshot().position, Duration::ZERO);

        fx.send(Command::Previous).await;
        assert_eq!(fx.app.snapshot().queue_index, Some(0));
    }

    #[tokio::test]
    async fn volume_and_speed_reach_the_engine_and_the_snapshot() {
        let mut fx = Fixture::new();
        fx.send(Command::SetVolume(0.37)).await;
        fx.send(Command::SetSpeed(1.25)).await;
        assert_eq!(fx.engine.volume(), 0.37);
        assert_eq!(fx.app.snapshot().speed, 1.25);
        assert!(fx.app.dispatch(Command::SetSpeed(9.0)).await.is_err());
        assert_eq!(
            fx.app.snapshot().speed,
            1.25,
            "a rejected speed changes nothing"
        );
    }

    #[tokio::test]
    async fn an_unplayable_track_reports_an_error_and_stops() {
        let fx = Fixture::new();
        let mut events = fx.app.subscribe();
        let mut ghost = fx.tracks[0].clone();
        ghost.id = "fake:does-not-exist".parse().expect("valid id");
        let result = fx
            .app
            .dispatch(Command::PlayTracks {
                tracks: vec![ghost],
                start: 0,
            })
            .await;
        assert!(matches!(
            result,
            Err(CoreError::Provider(ProviderError::NotFound(_)))
        ));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);

        // Every client hears about it, not only the one that asked.
        let mut errors = 0;
        while let Ok(event) = events.try_recv() {
            if matches!(event, Event::Error(_)) {
                errors += 1;
            }
        }
        assert_eq!(errors, 1);
    }

    #[tokio::test]
    async fn window_requests_are_passed_on_to_listeners() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::ShowWindow).await;
        fx.send(Command::ToggleWindow).await;
        fx.send(Command::Quit).await;
        assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested));
        assert_eq!(events.try_recv(), Ok(Event::ToggleWindowRequested));
        assert_eq!(events.try_recv(), Ok(Event::QuitRequested));
    }

    #[tokio::test]
    async fn events_are_broadcast_to_subscribers() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;

        let mut saw_queue = false;
        let mut saw_playing = false;
        while let Ok(event) = events.try_recv() {
            match event {
                Event::QueueChanged => saw_queue = true,
                Event::Player(s) if s.status == PlayerStatus::Playing => saw_playing = true,
                _ => {}
            }
        }
        assert!(saw_queue && saw_playing);
    }

    #[tokio::test]
    async fn a_slow_answer_does_not_replace_what_was_asked_for_since() {
        let (mut fx, gate) = Fixture::awkward(Some(0), false);
        let tracks = fx.tracks.clone();
        let app = fx.app.clone();
        let first =
            tokio::spawn(
                async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await },
            );
        // Let the first request get as far as waiting for its stream.
        tokio::task::yield_now().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        fx.send(Command::JumpTo(1)).await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));

        gate.notify_one();
        first.await.expect("task ran").expect("command succeeds");
        fx.pump().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    }

    #[tokio::test]
    async fn stopping_drops_a_track_that_is_still_being_found() {
        let (mut fx, gate) = Fixture::awkward(Some(0), false);
        let tracks = fx.tracks.clone();
        let app = fx.app.clone();
        let first =
            tokio::spawn(
                async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await },
            );
        tokio::task::yield_now().await;

        fx.send(Command::Stop).await;
        gate.notify_one();
        first.await.expect("task ran").expect("command succeeds");
        fx.pump().await;
        assert_eq!(fx.engine.loaded_url(), None);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    }

    #[tokio::test]
    async fn removing_the_current_track_moves_on_or_stops_at_the_end() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..3].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 1 }).await;

        fx.send(Command::RemoveFromQueue(1)).await;
        assert_eq!(fx.queue_ids(), ["t1", "t3"]);
        assert_eq!(fx.playing().as_deref(), Some("t3"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

        // Now the current track is the last one.
        fx.send(Command::RemoveFromQueue(1)).await;
        assert_eq!(fx.queue_ids(), ["t1"]);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.engine.state(), EngineState::Idle);

        fx.send(Command::RemoveFromQueue(7)).await;
        assert_eq!(fx.queue_ids(), ["t1"]);
        fx.send(Command::RemoveFromQueue(0)).await;
        assert!(fx.app.queue().is_empty());
        assert_eq!(fx.app.snapshot().queue_index, None);
    }

    #[tokio::test]
    async fn removing_another_track_leaves_playback_alone() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..3].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 2 }).await;
        fx.send(Command::Seek(Duration::from_secs(20))).await;

        fx.send(Command::RemoveFromQueue(0)).await;
        assert_eq!(fx.queue_ids(), ["t2", "t3"]);
        assert_eq!(fx.app.snapshot().queue_index, Some(1));
        assert_eq!(fx.playing().as_deref(), Some("t3"));
        assert_eq!(
            fx.app.snapshot().position,
            Duration::from_secs(20),
            "the track was not restarted"
        );
    }

    #[tokio::test]
    async fn removing_the_current_track_while_paused_stays_paused() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..3].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::Pause).await;

        fx.send(Command::RemoveFromQueue(0)).await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
    }

    #[tokio::test]
    async fn clearing_the_queue_stops_playback() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 2 }).await;

        fx.send(Command::ClearQueue).await;
        assert!(fx.app.queue().is_empty());
        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.status, PlayerStatus::Stopped);
        assert_eq!((snapshot.queue_len, snapshot.queue_index), (0, None));
        assert_eq!(
            (snapshot.position, snapshot.duration),
            (Duration::ZERO, None)
        );
        assert_eq!(fx.engine.state(), EngineState::Idle);
    }

    #[tokio::test]
    async fn autoplay_adds_similar_tracks_when_the_last_one_starts() {
        let mut fx = Fixture::new();
        fx.send(Command::SetAutoplay(true)).await;
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.queue_ids(), ["t1", "t2"], "not at the last track yet");

        fx.send(Command::Next).await;
        fx.settle().await;
        // What follows the last track, without the ones already queued.
        assert_eq!(fx.queue_ids(), ["t1", "t2", "t3", "t4", "t5"]);
        assert_eq!(fx.playing().as_deref(), Some("t2"), "playback carried on");
        assert_eq!(fx.app.snapshot().queue_len, 5);

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t3"));
    }

    #[tokio::test]
    async fn a_track_that_ends_before_more_arrive_waits_for_them() {
        let mut fx = Fixture::new();
        fx.send(Command::SetAutoplay(true)).await;
        let tracks = fx.tracks[..1].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;

        // The fetch has started but has had no chance to finish.
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    }

    #[tokio::test]
    async fn next_at_the_end_moves_on_once_more_tracks_arrive() {
        let mut fx = Fixture::new();
        fx.send(Command::SetAutoplay(true)).await;
        let tracks = fx.tracks[..1].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;

        fx.send(Command::Next).await;
        assert_eq!(fx.playing().as_deref(), Some("t1"), "still playing");
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
    }

    #[tokio::test]
    async fn the_queue_ends_where_it_ends_without_autoplay_or_when_repeating() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks {
            tracks: tracks.clone(),
            start: 1,
        })
        .await;
        fx.settle().await;
        assert_eq!(fx.queue_ids(), ["t1", "t2"], "autoplay is off");

        fx.send(Command::SetRepeat(RepeatMode::All)).await;
        fx.send(Command::SetAutoplay(true)).await;
        fx.settle().await;
        assert_eq!(
            fx.queue_ids(),
            ["t1", "t2"],
            "a repeating queue is not added to"
        );

        // Playing the queue once again: autoplay applies straight away.
        fx.send(Command::SetRepeat(RepeatMode::Off)).await;
        fx.settle().await;
        assert_eq!(fx.app.queue().len(), 5);
    }

    #[tokio::test]
    async fn tracks_fetched_for_a_queue_that_was_replaced_are_dropped() {
        let mut fx = Fixture::new();
        fx.send(Command::SetAutoplay(true)).await;
        let first = fx.tracks[..2].to_vec();
        let second = fx.tracks[3..].to_vec();
        // At the last track, so a fetch starts; it cannot finish yet.
        fx.send(Command::PlayTracks {
            tracks: first,
            start: 1,
        })
        .await;
        fx.send(Command::PlayTracks {
            tracks: second,
            start: 0,
        })
        .await;
        fx.settle().await;
        assert_eq!(fx.queue_ids(), ["t4", "t5"]);

        // The new queue still gets its own when it reaches its end.
        fx.send(Command::Next).await;
        fx.settle().await;
        assert_eq!(fx.queue_ids(), ["t4", "t5", "t1", "t2", "t3"]);
    }

    #[tokio::test]
    async fn when_nothing_more_can_be_found_playback_stops_and_says_why() {
        let (mut fx, _gate) = Fixture::awkward(None, true);
        fx.send(Command::SetAutoplay(true)).await;
        let mut events = fx.app.subscribe();
        let tracks = fx.tracks[..1].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        let mut messages = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let Event::Error(message) = event {
                messages.push(message);
            }
        }
        assert_eq!(messages.len(), 1);
        assert!(
            messages[0].starts_with("could not find more to play"),
            "{messages:?}"
        );
    }

    #[tokio::test]
    async fn a_failed_fetch_for_a_track_still_playing_is_not_an_error() {
        let (mut fx, _gate) = Fixture::awkward(None, true);
        fx.send(Command::SetAutoplay(true)).await;
        let mut events = fx.app.subscribe();
        let tracks = fx.tracks[..1].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }
    }

    #[tokio::test]
    async fn a_radio_plays_the_track_and_fills_the_queue_behind_it() {
        let mut fx = Fixture::new();
        // Asked for outright, so it works with autoplay off.
        let seed = fx.tracks[2].clone();
        fx.send(Command::StartRadio(seed)).await;
        assert_eq!(fx.playing().as_deref(), Some("t3"));
        fx.settle().await;
        assert_eq!(fx.queue_ids(), ["t3", "t1", "t2", "t4", "t5"]);
        assert_eq!(fx.app.snapshot().queue_index, Some(0));
    }

    #[tokio::test]
    async fn a_link_to_a_track_starts_a_radio_from_it() {
        let mut fx = Fixture::new();
        fx.send(Command::OpenLink("https://fake.example/track/t4".into()))
            .await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t4"));
        assert_eq!(fx.app.queue().len(), 5);
    }

    #[tokio::test]
    async fn a_link_nobody_recognises_is_reported() {
        let fx = Fixture::new();
        let mut events = fx.app.subscribe();
        for link in [
            "https://elsewhere.example/track/t4",
            "https://fake.example/track/no-such-track",
        ] {
            assert!(
                fx.app
                    .dispatch(Command::OpenLink(link.into()))
                    .await
                    .is_err(),
                "{link}"
            );
            assert!(
                matches!(events.try_recv(), Ok(Event::Error(_))),
                "{link} was not reported"
            );
        }
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    }

    #[tokio::test]
    async fn settings_follow_what_the_player_is_told() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::SetVolume(0.25)).await;
        fx.send(Command::SetSpeed(1.5)).await;
        fx.send(Command::SetAutoplay(true)).await;

        let settings = fx.app.settings();
        assert_eq!(settings.playback.volume, 0.25);
        assert_eq!(settings.playback.speed, 1.5);
        assert!(settings.playback.autoplay);
        let mut changes = 0;
        while let Ok(event) = events.try_recv() {
            if event == Event::SettingsChanged {
                changes += 1;
            }
        }
        assert_eq!(changes, 3);
    }

    #[tokio::test]
    async fn settings_that_are_only_kept_are_changed_by_command() {
        use crate::settings::{AccentSource, FontSize};

        let fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.app.dispatch(Command::SetVolume(0.4)).await.expect("set");

        let mut appearance = fx.app.settings().appearance;
        appearance.theme = "  nord ".to_owned();
        appearance.accent_source = AccentSource::Custom;
        appearance.accent_color = "not a colour".to_owned();
        appearance.font_size = FontSize::Large;
        fx.app
            .dispatch(Command::SetAppearance(appearance.clone()))
            .await
            .expect("set");
        let kept = fx.app.settings().appearance;
        assert_eq!(kept.theme, "nord");
        assert_eq!(kept.accent_color, "#b0b0b0");
        assert_eq!(kept.font_size, FontSize::Large);

        let mut general = fx.app.settings().general;
        general.minimize_to_tray = false;
        fx.app
            .dispatch(Command::SetGeneral(general))
            .await
            .expect("set");
        assert!(!fx.app.settings().general.minimize_to_tray);

        // Telling it what it already has is not a change.
        let changes = |events: &mut broadcast::Receiver<Event>| {
            let mut count = 0;
            while let Ok(event) = events.try_recv() {
                if event == Event::SettingsChanged {
                    count += 1;
                }
            }
            count
        };
        assert_eq!(changes(&mut events), 3);
        fx.app
            .dispatch(Command::SetAppearance(kept))
            .await
            .expect("set");
        assert_eq!(changes(&mut events), 0);

        // An import leaves the playback settings alone.
        let mut imported = Settings::default();
        imported.general.start_minimized = true;
        imported.playback.volume = 1.0;
        fx.app
            .dispatch(Command::ImportSettings(Box::new(imported)))
            .await
            .expect("imported");
        let settings = fx.app.settings();
        assert!(settings.general.start_minimized);
        assert_eq!(settings.playback.volume, 0.4);
        assert_eq!(settings.appearance.theme, "system");

        fx.app.dispatch(Command::ShowSettings).await.expect("asked");
        let mut asked = false;
        while let Ok(event) = events.try_recv() {
            asked |= event == Event::ShowSettingsRequested;
        }
        assert!(asked);
    }

    #[tokio::test]
    async fn restoring_settings_sets_the_volume_and_speed() {
        let fx = Fixture::new();
        let mut settings = Settings::default();
        settings.playback.volume = 0.6;
        settings.playback.speed = 1.25;
        // A value the engine could not use, as a hand-edited file may hold.
        settings.playback.speed = 99.0;
        fx.app.restore(settings.clone());
        assert_eq!(fx.engine.volume(), 0.6);
        assert_eq!(fx.app.snapshot().volume, 0.6);
        assert_eq!(fx.app.snapshot().speed, 1.0);
        assert_eq!(fx.engine.speed(), 1.0);

        settings.playback.speed = 1.25;
        fx.app.restore(settings);
        assert_eq!(fx.engine.speed(), 1.25);
        assert_eq!(fx.app.settings().playback.speed, 1.25);
    }

    #[tokio::test]
    async fn the_tray_says_when_it_is_on_show() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        assert!(!fx.app.tray_present());
        fx.send(Command::SetTrayPresent(true)).await;
        assert!(fx.app.tray_present());
        assert_eq!(events.try_recv(), Ok(Event::TrayChanged(true)));
    }

    #[tokio::test]
    async fn the_track_before_is_silenced_while_the_next_one_is_found() {
        let (mut fx, gate) = Fixture::awkward(Some(1), false);
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::Seek(Duration::from_secs(30))).await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));

        let app = fx.app.clone();
        let jump = tokio::spawn(async move { app.dispatch(Command::Next).await });
        tokio::task::yield_now().await;
        fx.pump().await;
        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.status, PlayerStatus::Loading);
        assert_eq!(
            snapshot.track.map(|t| t.id.raw().to_owned()).as_deref(),
            Some("t2")
        );
        assert_eq!(snapshot.position, Duration::ZERO);
        assert_eq!(fx.engine.loaded_url(), None, "the old track was stopped");

        // A position the old track reported just before it stopped.
        fx.app
            .on_audio_event(AudioEvent::Position(Duration::from_secs(31)))
            .await;
        assert_eq!(fx.app.snapshot().position, Duration::ZERO);

        gate.notify_one();
        jump.await.expect("task ran").expect("command succeeds");
        fx.pump().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    }

    #[tokio::test]
    async fn a_repeated_track_is_not_looked_for_again() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::SetRepeat(RepeatMode::One)).await;

        for _ in 0..3 {
            fx.engine.finish();
            fx.pump().await;
            fx.settle().await;
            assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
            assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        }
        assert_eq!(fx.asked(), ["t1"]);
    }

    #[tokio::test]
    async fn the_next_stream_is_found_while_the_current_track_plays() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = fx.tracks[..3].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2"]);
        assert_eq!(fx.playing().as_deref(), Some("t1"), "nothing moved");

        // Moving on uses what was found, and looks one further ahead.
        fx.send(Command::Next).await;
        fx.settle().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.asked(), ["t1", "t2", "t3"]);

        // Going back uses what is still kept.
        fx.send(Command::Previous).await;
        fx.settle().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
    }

    #[tokio::test]
    async fn a_track_added_behind_the_last_one_is_found_ahead_too() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1"]);

        fx.send(Command::Enqueue(vec![fx.tracks[2].clone()])).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t3"]);

        // Something put in front of it becomes the next one instead.
        fx.send(Command::PlayNext(fx.tracks[1].clone())).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t3", "t2"]);
    }

    #[tokio::test]
    async fn moving_on_waits_for_a_search_already_under_way() {
        let (mut fx, gate) = Fixture::awkward(Some(1), false);
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2"], "the slow one is being found");

        let app = fx.app.clone();
        let jump = tokio::spawn(async move { app.dispatch(Command::Next).await });
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        gate.notify_one();
        jump.await.expect("task ran").expect("command succeeds");
        fx.pump().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.asked(), ["t1", "t2"], "asked once, not twice");
    }

    #[tokio::test]
    async fn streams_are_asked_for_as_the_account_only_when_the_user_chose_it() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = fx.tracks[..2].to_vec();
        let start = |tracks: &[Track]| Command::PlayTracks {
            tracks: tracks.to_vec(),
            start: 0,
        };
        assert!(!fx.app.settings().playback.signed_in_streams);
        fx.send(start(&tracks)).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2"], "the next one is found ahead");

        // Switching it on drops what was found as nobody, and the track
        // that follows is found again at once.
        let mut events = fx.app.subscribe();
        fx.send(Command::SetSignedInStreams(true)).await;
        fx.settle().await;
        assert!(fx.app.settings().playback.signed_in_streams);
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(heard.contains(&Event::SettingsChanged));
        assert_eq!(fx.asked(), ["t1", "t2", "t2+account"]);
        fx.send(start(&tracks)).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t2+account", "t1+account"]);

        // Choosing what is already chosen changes nothing.
        let mut events = fx.app.subscribe();
        fx.send(Command::SetSignedInStreams(true)).await;
        fx.settle().await;
        assert!(events.try_recv().is_err());
        assert_eq!(fx.asked().len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn skipping_through_a_queue_asks_only_about_the_track_stopped_at() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..5].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        assert_eq!(fx.asked(), ["t1"]);

        // Three skips, each sooner after the last than the wait.
        let mut skips = Vec::new();
        for _ in 0..3 {
            let app = fx.app.clone();
            skips.push(tokio::spawn(
                async move { app.dispatch(Command::Next).await },
            ));
            tokio::time::sleep(LOAD_DELAY / 5).await;
        }
        for skip in skips {
            skip.await
                .expect("not cancelled")
                .expect("command succeeds");
        }
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t4"));
        assert_eq!(fx.asked(), ["t1", "t4"], "nobody stopped at t2 or t3");

        // Left alone, the track that follows is asked about, and no more
        // than that however long the queue is left.
        tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t4", "t5"]);
        tokio::time::sleep(Duration::from_secs(600)).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t4", "t5"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_queue_changes_asks_about_the_next_track_once() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..5].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1"], "the queue has only just been made");
        tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2"], "one track ahead, not four");

        // The track that follows is taken out, then the one that took its
        // place: what follows changed twice in a moment.
        for _ in 0..2 {
            fx.send(Command::RemoveFromQueue(1)).await;
            tokio::time::sleep(AHEAD_DELAY / 10).await;
            fx.settle().await;
        }
        assert_eq!(fx.queue_ids(), ["t1", "t4", "t5"]);
        assert_eq!(fx.asked(), ["t1", "t2"], "not while it is still changing");
        tokio::time::sleep(AHEAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t4"], "t3 was never going to play");
    }

    #[tokio::test(start_paused = true)]
    async fn a_track_stopped_before_its_stream_was_asked_for_is_never_asked_about() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..2].to_vec();
        let app = fx.app.clone();
        let play =
            tokio::spawn(
                async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await },
            );
        tokio::time::sleep(LOAD_DELAY / 5).await;
        fx.send(Command::Stop).await;
        play.await
            .expect("not cancelled")
            .expect("command succeeds");
        tokio::time::sleep(Duration::from_secs(60)).await;
        fx.settle().await;
        assert!(fx.asked().is_empty(), "{:?}", fx.asked());
    }

    #[tokio::test]
    async fn a_kept_stream_that_stopped_working_is_looked_for_again_once() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::SetRepeat(RepeatMode::One)).await;
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.asked(), ["t1"], "the second time used the kept stream");

        let mut events = fx.app.subscribe();
        let refused = || AudioEvent::Failed(AudioError::Stream("refused".into()));
        fx.app.on_audio_event(refused()).await;
        fx.pump().await;
        assert_eq!(fx.asked(), ["t1", "t1"]);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }

        // A stream found just now that fails is a real failure.
        fx.app.on_audio_event(refused()).await;
        fx.pump().await;
        assert_eq!(fx.asked(), ["t1", "t1"]);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        let mut reported = false;
        while let Ok(event) = events.try_recv() {
            reported |= matches!(event, Event::Error(_));
        }
        assert!(reported);
    }

    #[tokio::test]
    async fn shuffling_and_moving_leave_the_playing_track_alone() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = fx.tracks.clone();
        let all = tracks.len();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        let mut events = fx.app.subscribe();

        fx.send(Command::SetShuffle(true)).await;
        fx.settle().await;
        let snapshot = fx.app.snapshot();
        assert!(snapshot.shuffle);
        assert_eq!(snapshot.status, PlayerStatus::Playing);
        assert_eq!(fx.playing().as_deref(), Some("t1"));
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        assert!(matches!(events.try_recv(), Ok(Event::QueueChanged)));

        // Whatever follows now has its stream found ahead of time.
        let next = fx.queue_ids()[1].clone();
        assert!(fx.asked().contains(&next), "{:?} lacks {next}", fx.asked());

        fx.send(Command::MoveInQueue {
            from: 0,
            to: all - 1,
        })
        .await;
        assert_eq!(fx.app.snapshot().queue_index, Some(all - 1));
        assert_eq!(fx.playing().as_deref(), Some("t1"));
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));

        fx.send(Command::SetShuffle(false)).await;
        let ids = fx.queue_ids();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids.len(), all);
        assert_eq!(fx.playing().as_deref(), Some("t1"));
        assert!(!fx.app.snapshot().shuffle);
        assert_eq!(sorted.len(), all);
    }

    #[tokio::test]
    async fn a_link_to_a_page_asks_the_interface_to_show_it() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::OpenLink("https://fake.example/album/al2".into()))
            .await;
        let Ok(Event::OpenPageRequested(PageRef::Album(id))) = events.try_recv() else {
            panic!("the album was asked for");
        };
        assert_eq!(
            fx.app.snapshot().status,
            PlayerStatus::Stopped,
            "nothing plays"
        );

        // And the page can then be read through the App.
        let (album, tracks) = fx.app.album(&id).await.expect("the album opens");
        assert_eq!(album.title, "Lanterns");
        assert_eq!(tracks.len(), 2);

        fx.send(Command::OpenLink("https://fake.example/artist/ar1".into()))
            .await;
        assert!(matches!(
            events.try_recv(),
            Ok(Event::OpenPageRequested(PageRef::Artist(_)))
        ));
        fx.send(Command::OpenLink(
            "https://fake.example/playlist/pl1".into(),
        ))
        .await;
        let Ok(Event::OpenPageRequested(PageRef::Playlist(id))) = events.try_recv() else {
            panic!("the playlist was asked for");
        };
        assert_eq!(fx.app.playlist(&id).await.expect("opens").1.len(), 5);
    }
    #[tokio::test]
    async fn signing_in_and_out_is_heard_by_everyone() {
        let mut fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        let mut events = fx.app.subscribe();
        assert!(fx.app.can(&fake, Capability::Auth));
        assert_eq!(fx.app.account(&fake), AuthState::SignedOut);
        assert!(matches!(
            fx.app.library(&fake, LibrarySection::Playlists).await,
            Err(CoreError::Provider(ProviderError::AuthRequired))
        ));

        // A wrong word is an error for whoever asked, and nothing changes.
        let wrong = Command::SignIn {
            provider: fake.clone(),
            credentials: Credentials::CookieHeader("guess".into()),
        };
        assert!(fx.app.dispatch(wrong).await.is_err());
        assert!(events.try_recv().is_err());

        fx.send(Command::SignIn {
            provider: fake.clone(),
            credentials: FakeProvider::credentials(),
        })
        .await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::AccountChanged(fake.clone()))
        );
        let AuthState::SignedIn(account) = fx.app.account(&fake) else {
            panic!("signed in");
        };
        assert_eq!(account.name, FakeProvider::LISTENER);
        let playlists = fx.app.library(&fake, LibrarySection::Playlists).await;
        assert_eq!(playlists.expect("the library opens").len(), 2);

        fx.send(Command::SignOut(fake.clone())).await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::AccountChanged(fake.clone()))
        );
        assert_eq!(fx.app.account(&fake), AuthState::SignedOut);
    }

    #[tokio::test]
    async fn a_sign_in_from_an_earlier_run_is_taken_up_at_start() {
        let fake = ProviderId::new("fake").unwrap();
        // The provider is already signed in, as it is once it has found
        // its saved sign-in; the core has not heard yet.
        let provider = FakeProvider::new();
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        assert_eq!(app.account(&fake), AuthState::SignedOut);
        let mut events = app.subscribe();
        app.refresh_accounts().await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::AccountChanged(fake.clone()))
        );
        assert!(matches!(app.account(&fake), AuthState::SignedIn(_)));
        // Asking again changes nothing and says nothing.
        app.refresh_accounts().await;
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_rating_reaches_the_service_the_queue_and_the_player() {
        let mut fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        fx.send(Command::SignIn {
            provider: fake.clone(),
            credentials: FakeProvider::credentials(),
        })
        .await;
        let tracks = fx.tracks[..2].to_vec();
        let (first, second) = (tracks[0].id.clone(), tracks[1].id.clone());
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        let mut events = fx.app.subscribe();

        fx.send(Command::Rate {
            track: first.clone(),
            status: LikeStatus::Liked,
        })
        .await;
        assert_eq!(
            fx.app.snapshot().track.map(|track| track.like),
            Some(LikeStatus::Liked)
        );
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(heard.iter().any(|event| matches!(event, Event::Player(_))));
        assert!(heard.contains(&Event::Rated {
            track: first.clone(),
            status: LikeStatus::Liked
        }));
        let liked = fx.app.library(&fake, LibrarySection::Liked).await.unwrap();
        assert_eq!(liked.len(), 1);

        // Rating a track that is queued but not playing leaves the player
        // alone.
        fx.send(Command::Rate {
            track: second.clone(),
            status: LikeStatus::Liked,
        })
        .await;
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(!heard.iter().any(|event| matches!(event, Event::Player(_))));
        assert_eq!(fx.app.queue()[1].like, LikeStatus::Liked);

        // Signed out, a rating is refused, and the window is told why.
        fx.send(Command::SignOut(fake)).await;
        let mut events = fx.app.subscribe();
        let refused = fx
            .app
            .dispatch(Command::Rate {
                track: first,
                status: LikeStatus::Indifferent,
            })
            .await;
        assert!(matches!(
            refused,
            Err(CoreError::Provider(ProviderError::AuthRequired))
        ));
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::Error("sign in to use this".into()))
        );
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn playlist_edits_reach_the_service_and_are_announced() {
        let mut fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        fx.send(Command::SignIn {
            provider: fake,
            credentials: FakeProvider::credentials(),
        })
        .await;
        let mix: PlaylistId = "fake:pl2".parse().unwrap();
        let track = fx.tracks[0].id.clone();
        let mut events = fx.app.subscribe();

        fx.send(Command::AddToPlaylist {
            playlist: mix.clone(),
            tracks: vec![track.clone()],
        })
        .await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::PlaylistChanged(mix.clone()))
        );
        assert_eq!(fx.app.playlist(&mix).await.unwrap().1.len(), 3);

        fx.send(Command::RemoveFromPlaylist {
            playlist: mix.clone(),
            tracks: vec![track],
        })
        .await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::PlaylistChanged(mix.clone()))
        );
        assert_eq!(fx.app.playlist(&mix).await.unwrap().1.len(), 2);
    }

    #[tokio::test]
    async fn home_and_explore_are_read_through_the_app() {
        let fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        let home = fx.app.home(&fake).await.expect("home opens");
        assert_eq!(home.shelves[0].title, "Quick picks");
        let explore = fx.app.explore(&fake).await.expect("explore opens");
        assert_eq!(explore.shelves.len(), 2);
    }
}
