// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The App API: queries, commands and events.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_audio::{AudioEngine, AudioError, AudioEvent, EngineState};
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, CategoryId, Comments, Episode, Item, LikeStatus, Page,
    Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchQuery, SearchResults,
    SearchSuggestion, Track, TrackId,
};
use azmusic_provider::{
    Account, AudioQuality, AuthState, Browser, Capability, Credentials, LibrarySection, LinkTarget,
    NewPlaylist, Playback, PlaylistPrivacy, Provider, ProviderError, Requirement, ResolveOptions,
    StreamDescriptor,
};
use tokio::sync::broadcast;

use crate::activation::ActivationToken;
use crate::extras::{DiscordState, PluginInfo, PluginSlot, PluginWidget, UpdateState};
use crate::settings::{Appearance, Discord, General};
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
    /// A podcast: the show and its episodes.
    Podcast(PodcastId),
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
    /// Ask for streams of another quality. The track that is playing or
    /// being loaded carries on as it is and is not asked about again;
    /// streams found at the old quality are dropped, so the change holds
    /// from the next track to be loaded.
    SetAudioQuality(AudioQuality),
    /// Change how the window and start-up behave. Listeners hear
    /// [`Event::SettingsChanged`], as for every setting.
    SetGeneral(General),
    /// Change the theme, the accent or the text size. The core only keeps
    /// these; the interface is what draws with them.
    SetAppearance(Appearance),
    /// Change whether and how the song is shown on Discord. The presence
    /// task hears [`Event::SettingsChanged`] and follows.
    SetDiscord(Discord),
    /// Take up settings read from somewhere else, such as the application
    /// this one replaces: everything but the playback settings, which stay
    /// as they are.
    ImportSettings(Box<Settings>),
    /// Says whether a tray icon is on show. Sent by the tray, so the window
    /// knows whether hiding itself would leave the user a way back.
    SetTrayPresent(bool),
    /// Bring the window to the front. Sent by clients with no window of
    /// their own, such as MPRIS, the tray or a second launch; the interface
    /// hears it as [`Event::ShowWindowRequested`]. A client the desktop
    /// gave an activation token, as it does a second launch, passes it
    /// on: without one a Wayland compositor may keep the window where it
    /// is.
    ShowWindow(Option<ActivationToken>),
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
    /// Tell the user, in words, that something failed. For clients that
    /// do work the core does not see, such as the task that keeps the
    /// desktop's autostart entry. Listeners hear [`Event::Error`].
    ReportError(String),
    /// Switch a plugin on or off. Switching one on is the user agreeing to
    /// what it asks for at that moment, which is kept with the setting.
    /// The plugin host hears [`Event::SettingsChanged`] and starts or
    /// stops it.
    SetPluginEnabled {
        /// The plugin's id.
        id: String,
        /// On or off.
        enabled: bool,
    },
    /// Stop offering a plugin that ships with azmusic for what it would
    /// show (`lyrics`), or offer it again. Kept in the settings; the
    /// plugin stays listed there either way. See [`App::plugin_offer`].
    SetOfferDeclined {
        /// What was offered: a role from a manifest's `provides`.
        role: String,
        /// Whether to keep the offer away.
        declined: bool,
    },
    /// Says which plugins there are and how each is doing. Sent by the
    /// plugin host; listeners hear [`Event::PluginsChanged`].
    SetPlugins(Vec<PluginInfo>),
    /// Replaces what a plugin shows in one slot; an empty list takes it
    /// away. Sent by the plugin host; the interface hears
    /// [`Event::PluginWidgetsChanged`].
    SetPluginWidgets {
        /// The plugin's id.
        plugin: String,
        /// Where.
        slot: PluginSlot,
        /// What to draw there.
        widgets: Vec<PluginWidget>,
    },
    /// The user used a widget a plugin had drawn. Sent by the interface;
    /// the plugin host hears it as [`Event::PluginAction`].
    PluginAction {
        /// The plugin's id.
        plugin: String,
        /// The widget's id.
        widget: String,
        /// The new value of a switch or a slider.
        value: Option<String>,
    },
    /// Look for a newer version now. The updater hears
    /// [`Event::UpdateCheckRequested`].
    CheckForUpdate,
    /// Fetch the newer version that was found and put it in place. The
    /// updater hears [`Event::UpdateInstallRequested`].
    InstallUpdate,
    /// Says how far an update has got. Sent by the updater; listeners hear
    /// [`Event::UpdateChanged`].
    SetUpdateState(UpdateState),
    /// Says how showing the song on Discord stands. Sent by the presence
    /// task; listeners hear [`Event::DiscordChanged`].
    SetDiscordState(DiscordState),
    /// Close the application and start it again, to run a version just
    /// put in place. The interface hears [`Event::RestartRequested`] and
    /// closes as it does for [`Command::Quit`]; whoever started the
    /// application starts it again.
    Restart,
    /// Look again at what the providers need from the computer, such as
    /// a program that finds the audio: [`App::check_requirements`]. The
    /// command is done when the look is; listeners hear
    /// [`Event::RequirementsChanged`] if the answer is a different one.
    CheckRequirements,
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
    /// Make a playlist in the signed-in user's library. The title and the
    /// description are sent without the spaces around them. Listeners
    /// hear [`Event::PlaylistCreated`]; a failure is sent as
    /// [`Event::Error`], as for every change to a playlist.
    CreatePlaylist {
        /// The service to make it at.
        provider: ProviderId,
        /// Its title.
        title: String,
        /// What it says about itself. May be empty.
        description: String,
        /// Who may see it.
        privacy: PlaylistPrivacy,
        /// The tracks it starts with. May be none.
        tracks: Vec<TrackId>,
    },
    /// Give a playlist of the user's own another title, another
    /// description, or both; `None` leaves one as it is. Listeners hear
    /// [`Event::PlaylistEdited`].
    EditPlaylist {
        /// The playlist.
        playlist: PlaylistId,
        /// Its new title.
        title: Option<String>,
        /// Its new description. An empty one takes the description away.
        description: Option<String>,
    },
    /// Delete a playlist of the user's own, for good. Listeners hear
    /// [`Event::PlaylistDeleted`].
    DeletePlaylist(PlaylistId),
    /// Tell the service what is played, so the account's history and the
    /// service's suggestions follow, or stop telling it. See
    /// [`crate::settings::PlaybackSettings::report_plays`].
    SetReportPlays(bool),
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
    /// A client asked for the window to be brought to the front, with
    /// the desktop's token for doing so if it was given one.
    ShowWindowRequested(Option<ActivationToken>),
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
    /// The plugins, or how one is doing, changed. Read them with
    /// [`App::plugins`].
    PluginsChanged,
    /// What plugins show in a slot changed. Read it with
    /// [`App::plugin_widgets`].
    PluginWidgetsChanged(PluginSlot),
    /// The user used a widget a plugin had drawn.
    PluginAction {
        /// The plugin's id.
        plugin: String,
        /// The widget's id.
        widget: String,
        /// The new value of a switch or a slider.
        value: Option<String>,
    },
    /// How far an update has got changed. Read it with [`App::update`].
    UpdateChanged,
    /// What the providers need from the computer was looked at, and the
    /// answer differs from the one before. Read it with
    /// [`App::requirements`].
    RequirementsChanged,
    /// How showing the song on Discord stands changed. Read it with
    /// [`App::discord`].
    DiscordChanged,
    /// A client asked for a look for a newer version.
    UpdateCheckRequested,
    /// A client asked for the newer version to be put in place.
    UpdateInstallRequested,
    /// A client asked for the application to close and start again.
    RestartRequested,
    /// The service made a playlist for the signed-in user. Carries it, so
    /// that lists of the user's playlists can add it without asking the
    /// service, whose own lists lag behind a change.
    PlaylistCreated(Playlist),
    /// A playlist's title, its description or both were changed. Carries
    /// what changed, as it is now.
    PlaylistEdited {
        /// The playlist.
        playlist: PlaylistId,
        /// Its title now, if that changed.
        title: Option<String>,
        /// Its description now, if that changed.
        description: Option<String>,
    },
    /// A playlist was deleted.
    PlaylistDeleted(PlaylistId),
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

/// The stream the engine was told plays when the current one ends.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueuedNext {
    /// The track it is the stream of.
    track: TrackId,
    /// Its address, which is how the engine names it when it moves on.
    url: String,
}

impl State {
    /// Notes that the track now loaded has started to play, and gives it
    /// the first time that is noted since it was loaded. A pause and a
    /// resume, a seek and a wait for more of the stream all bring
    /// "playing" round again; the load is still the same one.
    fn play_started(&mut self) -> Option<TrackId> {
        if self.status != PlayerStatus::Playing || self.play_noted == Some(self.load_generation) {
            return None;
        }
        self.play_noted = Some(self.load_generation);
        // The track this load was of, where it is known. A skip moves
        // the queue on a moment before it begins the next load, and the
        // track that has just started is then no longer the current one.
        match &self.loaded {
            Some((generation, track)) if *generation == self.load_generation => Some(track.clone()),
            _ => self.queue.current().map(|track| track.id.clone()),
        }
    }

    /// Notes that the engine is being stopped, or has stopped by itself:
    /// it has nothing loaded and nothing queued.
    fn engine_unloaded(&mut self) {
        self.queued_next = None;
        self.taken_back = None;
        self.unloaded = true;
    }
}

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
    /// The plugins the host last told of.
    plugins: Vec<PluginInfo>,
    /// What each plugin shows in each slot.
    plugin_widgets: BTreeMap<(String, PluginSlot), Vec<PluginWidget>>,
    /// How far an update has got, as the updater last told.
    update: UpdateState,
    /// What the providers need from the computer and whether it is
    /// there, as last looked at. `None` until the first look is done.
    requirements: Option<Vec<Requirement>>,
    /// Counts the looks at what the providers need. A look takes a
    /// moment, and the answer of one begun before another is dropped.
    requirements_asked: u64,
    /// How showing the song on Discord stands, as the presence task last
    /// told.
    discord: DiscordState,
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
    /// The count at which the wait before looking ahead last ran out:
    /// equal to `ahead_generation` while the queue has been left alone.
    ahead_settled: u64,
    /// What the engine has been handed to play after the current track,
    /// without a gap. Whatever changes which track follows takes it back
    /// ([`App::prepare_next`]), and so does every load and stop.
    queued_next: Option<QueuedNext>,
    /// The address of the stream last taken back from the engine since it
    /// was handed the current one. The engine may have gone on to it a
    /// moment before it was told not to.
    taken_back: Option<String>,
    /// Whether the engine has been stopped, or has never been handed a
    /// stream, since the core last loaded one. Whatever it then says it
    /// is doing was true of a stream that is gone: its events arrive a
    /// moment after the fact.
    unloaded: bool,
    /// The waits before a stream is asked for: [`LOAD_DELAY`] and
    /// [`AHEAD_DELAY`], apart from in tests.
    load_delay: Duration,
    ahead_delay: Duration,
    /// The load ([`State::load_generation`]) whose track was last seen to
    /// start playing. A track counts as played once for each load that
    /// gets as far as playing, which is what the service is told.
    play_noted: Option<u64>,
    /// The track [`App::load_current`] last began to load, and the load
    /// it was. The engine moving on by itself is a load with no entry
    /// here: the queue moves in the same breath, so its current track is
    /// the one.
    loaded: Option<(u64, TrackId)>,
}

/// The application core. Cheap to clone; all clones share one state.
#[derive(Clone)]
pub struct App {
    providers: Arc<BTreeMap<ProviderId, Arc<dyn Provider>>>,
    engine: Arc<dyn AudioEngine>,
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<Event>,
    /// What was reported before anyone was there to show it: see
    /// [`App::subscribe_from_the_start`]. `None` once that was called.
    early_errors: Arc<Mutex<Option<Vec<String>>>>,
}

/// How many failures are kept for the window to show when it opens. The
/// first few are the ones that say what went wrong.
const EARLY_ERRORS: usize = 8;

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
            plugins: Vec::new(),
            plugin_widgets: BTreeMap::new(),
            update: UpdateState::default(),
            requirements: None,
            requirements_asked: 0,
            discord: DiscordState::default(),
            accounts: HashMap::new(),
            queue_epoch: 0,
            load_generation: 0,
            extension: Extension::Idle,
            streams: Streams::default(),
            reused_stream: false,
            ahead_generation: 0,
            ahead_settled: 0,
            queued_next: None,
            taken_back: None,
            unloaded: true,
            load_delay: LOAD_DELAY,
            ahead_delay: AHEAD_DELAY,
            play_noted: None,
            loaded: None,
        };
        Self {
            providers: Arc::new(providers),
            engine,
            state: Arc::new(Mutex::new(state)),
            events,
            early_errors: Arc::new(Mutex::new(Some(Vec::new()))),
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

    /// The plugins the host found, in the order it gave them.
    pub fn plugins(&self) -> Vec<PluginInfo> {
        self.lock().plugins.clone()
    }

    /// The plugin to offer the user for a role such as
    /// [`LYRICS_ROLE`](crate::LYRICS_ROLE), where what it would show is
    /// missing: one that ships with azmusic and is not running, unless
    /// the user said not to offer it again. `offered` in `extras.rs` has
    /// the rule.
    pub fn plugin_offer(&self, role: &str) -> Option<PluginInfo> {
        let state = self.lock();
        let declined = &state.settings.plugins.declined_offers;
        crate::extras::offered(&state.plugins, declined, role).cloned()
    }

    /// What plugins show in a slot: each plugin that shows something
    /// there, by id, with its widgets.
    pub fn plugin_widgets(&self, slot: PluginSlot) -> Vec<(String, Vec<PluginWidget>)> {
        self.lock()
            .plugin_widgets
            .iter()
            .filter(|((_, at), _)| *at == slot)
            .map(|((plugin, _), widgets)| (plugin.clone(), widgets.clone()))
            .collect()
    }

    /// How far an update of the application has got.
    pub fn update(&self) -> UpdateState {
        self.lock().update.clone()
    }

    /// What the providers need from the computer that azmusic does not
    /// bring along, and whether each is there, as last looked at. `None`
    /// until [`App::check_requirements`] has finished once.
    pub fn requirements(&self) -> Option<Vec<Requirement>> {
        self.lock().requirements.clone()
    }

    /// Asks every provider what it needs from the computer and keeps the
    /// answers; listeners hear [`Event::RequirementsChanged`] when they
    /// differ from the ones before. A provider answers without asking its
    /// service anything, but may run programs to find out, which takes a
    /// moment: call this at start-up from a task, as
    /// [`App::refresh_accounts`] is, so the window does not wait for it.
    pub async fn check_requirements(&self) {
        let asked = {
            let mut state = self.lock();
            state.requirements_asked += 1;
            state.requirements_asked
        };
        let mut found = Vec::new();
        for provider in self.providers.values() {
            found.extend(provider.requirements().await);
        }
        {
            let mut state = self.lock();
            // A look begun after this one knows better, or soon will.
            if state.requirements_asked != asked || state.requirements.as_ref() == Some(&found) {
                return;
            }
            state.requirements = Some(found.clone());
        }
        for requirement in &found {
            let version = requirement.version.as_deref().unwrap_or("not known");
            if requirement.is_met() {
                tracing::info!(name = %requirement.name, version, "found what playback needs");
            } else {
                tracing::warn!(
                    name = %requirement.name,
                    state = ?requirement.state,
                    "something playback needs is not there or will not do"
                );
            }
        }
        self.emit(Event::RequirementsChanged);
    }

    /// What plays the audio and where the sound goes, in a few words for
    /// the diagnostics page.
    pub fn audio_engine(&self) -> String {
        self.engine.describe()
    }

    /// How showing the song on Discord stands.
    pub fn discord(&self) -> DiscordState {
        self.lock().discord.clone()
    }

    /// The web address of a track's own page, when its provider has one
    /// to give. Worked out from the id alone; nothing is asked of the
    /// service.
    pub fn track_url(&self, track: &TrackId) -> Option<String> {
        self.providers.get(track.provider())?.track_url(track)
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

    /// A new receiver, and the failures reported before this was first
    /// called, for the one client that shows failures to the user.
    ///
    /// A task started with the application can fail before there is a
    /// window: the login entry cannot be written, a link given at
    /// start-up cannot be loaded. An event is only heard by who is
    /// listening when it is sent, so those would be told to nobody. No
    /// failure is both in the list and still to come on the receiver.
    pub fn subscribe_from_the_start(&self) -> (broadcast::Receiver<Event>, Vec<String>) {
        let mut early = self
            .early_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let events = self.events.subscribe();
        (events, early.take().unwrap_or_default())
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

    /// The browsers on this computer a provider could read a sign-in out
    /// of, to be given back as [`Credentials::Browser`] in
    /// [`Command::SignIn`]. None for a provider that is not registered or
    /// that reads no browsers. Nothing is read to find this out.
    pub async fn sign_in_browsers(&self, provider: &ProviderId) -> Vec<Browser> {
        match self.providers.get(provider) {
            Some(provider) => provider.sign_in_browsers().await,
            None => Vec::new(),
        }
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
            self.emit_error(error.to_string());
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

    /// The searches a provider offers for a partly typed one, `prefix`
    /// being what has been typed so far. For nothing, or nothing but
    /// spaces, there are none and the provider is not asked.
    pub async fn search_suggestions(
        &self,
        provider: &ProviderId,
        prefix: &str,
    ) -> Result<Vec<SearchSuggestion>, CoreError> {
        let source = self.provider(provider)?;
        if prefix.trim().is_empty() {
            return Ok(Vec::new());
        }
        let answer = source.search_suggestions(prefix).await;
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

    /// The moods and genres a provider sorts its playlists under: a page
    /// whose shelves are the groups of them. A provider that does not
    /// advertise [`Capability::Moods`] is not asked.
    pub async fn moods(&self, provider: &ProviderId) -> Result<Page, CoreError> {
        let asked = self.provider(provider)?;
        if !asked.capabilities().has(Capability::Moods) {
            return Err(ProviderError::Unsupported(Capability::Moods).into());
        }
        let answer = asked.moods().await;
        self.heard(provider, answer)
    }

    /// One mood or genre: its shelves of playlists.
    pub async fn category(&self, id: &CategoryId) -> Result<Page, CoreError> {
        let asked = self.provider(id.provider())?;
        if !asked.capabilities().has(Capability::Moods) {
            return Err(ProviderError::Unsupported(Capability::Moods).into());
        }
        let answer = asked.category(id).await;
        self.heard(id.provider(), answer)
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

    /// The lyrics the track's own service has for it, or `None` when it
    /// has none. They may come without times.
    ///
    /// Nothing in the core asks for these, and no client should for a
    /// track nobody is looking at the lyrics of: each call is a request to
    /// the service, or two.
    pub async fn lyrics(
        &self,
        track: &TrackId,
    ) -> Result<Option<azmusic_model::Lyrics>, CoreError> {
        let answer = self.provider(track.provider())?.lyrics(track).await;
        self.heard(track.provider(), answer)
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

    /// A podcast and its episodes, newest first.
    pub async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>), CoreError> {
        let answer = self.provider(id.provider())?.podcast(id).await;
        self.heard(id.provider(), answer)
    }

    /// Some of what listeners wrote under a track: the first of it, or,
    /// given what an earlier answer held as `more`, what comes after.
    ///
    /// Nothing in the core asks for this. It is for whoever shows the
    /// comments, when the user opens them: asking for every track that
    /// plays would be a request to the service per track for something
    /// few look at.
    pub async fn comments(
        &self,
        track: &TrackId,
        more: Option<&str>,
    ) -> Result<Comments, CoreError> {
        let answer = self.provider(track.provider())?.comments(track, more).await;
        self.heard(track.provider(), answer)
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
                    state.engine_unloaded();
                }
                self.emit(Event::QueueChanged);
                self.emit_player();
                Ok(self.engine.stop()?)
            }
            Command::StartRadio(track) => self.start_radio(track).await,
            Command::OpenLink(link) => {
                let result = self.open_link(&link).await;
                if let Err(error) = &result {
                    self.emit_error(error.to_string());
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
                    state.engine_unloaded();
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
            Command::SetAudioQuality(quality) => {
                let changed = {
                    let mut state = self.lock();
                    let changed = state.settings.playback.audio_quality != quality;
                    state.settings.playback.audio_quality = quality;
                    if changed {
                        // Every kept stream was found at the old quality,
                        // the one handed to the engine to play next
                        // included.
                        state.streams.clear();
                    }
                    changed
                };
                if changed {
                    self.emit(Event::SettingsChanged);
                    // Takes back what the engine was to play next, and
                    // finds that track's stream again once the setting
                    // has been left alone: one request, however many
                    // times the choice was changed on the way.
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
            Command::SetDiscord(discord) => {
                self.change_settings(|settings| settings.discord = discord);
                Ok(())
            }
            Command::ImportSettings(imported) => {
                self.change_settings(|settings| {
                    let before = std::mem::replace(settings, *imported);
                    settings.playback = before.playback;
                    // The old app had no word for this one.
                    settings.general.check_for_updates = before.general.check_for_updates;
                    // Plugins that are on stay on, with what was agreed
                    // for each. The ones the old app had on are added, and
                    // wait for the user to agree to what they ask.
                    let wanted = std::mem::replace(&mut settings.plugins, before.plugins);
                    for id in wanted.enabled {
                        if !settings.plugins.enabled.contains(&id) {
                            settings.plugins.enabled.push(id);
                        }
                    }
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
            Command::ShowWindow(token) => {
                self.emit(Event::ShowWindowRequested(token));
                Ok(())
            }
            Command::ReportError(message) => {
                self.emit_error(message);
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
            Command::SetPluginEnabled { id, enabled } => {
                let asks = self
                    .lock()
                    .plugins
                    .iter()
                    .find(|plugin| plugin.id == id)
                    .map(|plugin| plugin.permissions.clone())
                    .unwrap_or_default();
                self.change_settings(|settings| {
                    let plugins = &mut settings.plugins;
                    plugins.enabled.retain(|other| *other != id);
                    plugins.granted.remove(&id);
                    if enabled {
                        plugins.enabled.push(id.clone());
                        plugins.granted.insert(id, asks);
                    }
                });
                Ok(())
            }
            Command::SetOfferDeclined { role, declined } => {
                self.change_settings(|settings| {
                    let kept = &mut settings.plugins.declined_offers;
                    kept.retain(|other| *other != role);
                    if declined {
                        kept.push(role);
                    }
                });
                Ok(())
            }
            Command::SetPlugins(plugins) => {
                let gone: Vec<PluginSlot> = {
                    let mut state = self.lock();
                    let mut gone = Vec::new();
                    state.plugin_widgets.retain(|(id, slot), _| {
                        let running = plugins.iter().any(|p| p.id == *id && p.running);
                        if !running {
                            gone.push(*slot);
                        }
                        running
                    });
                    state.plugins = plugins;
                    gone
                };
                self.emit(Event::PluginsChanged);
                for slot in gone {
                    self.emit(Event::PluginWidgetsChanged(slot));
                }
                Ok(())
            }
            Command::SetPluginWidgets {
                plugin,
                slot,
                widgets,
            } => {
                {
                    let mut state = self.lock();
                    // Only a running plugin has anything on show. One that
                    // was stopped a moment ago may still be heard from, and
                    // nothing would ever take what it sent away again.
                    let running = state
                        .plugins
                        .iter()
                        .any(|known| known.id == plugin && known.running);
                    if !running {
                        tracing::debug!(%plugin, "widgets from a plugin that is not running; ignored");
                        return Ok(());
                    }
                    if widgets.is_empty() {
                        state.plugin_widgets.remove(&(plugin, slot));
                    } else {
                        state.plugin_widgets.insert((plugin, slot), widgets);
                    }
                }
                self.emit(Event::PluginWidgetsChanged(slot));
                Ok(())
            }
            Command::PluginAction {
                plugin,
                widget,
                value,
            } => {
                self.emit(Event::PluginAction {
                    plugin,
                    widget,
                    value,
                });
                Ok(())
            }
            Command::CheckForUpdate => {
                self.emit(Event::UpdateCheckRequested);
                Ok(())
            }
            Command::InstallUpdate => {
                self.emit(Event::UpdateInstallRequested);
                Ok(())
            }
            Command::SetUpdateState(update) => {
                let changed = {
                    let mut state = self.lock();
                    let changed = state.update != update;
                    state.update = update;
                    changed
                };
                if changed {
                    self.emit(Event::UpdateChanged);
                }
                Ok(())
            }
            Command::SetDiscordState(discord) => {
                let changed = {
                    let mut state = self.lock();
                    let changed = state.discord != discord;
                    state.discord = discord;
                    changed
                };
                if changed {
                    self.emit(Event::DiscordChanged);
                }
                Ok(())
            }
            Command::Restart => {
                self.emit(Event::RestartRequested);
                Ok(())
            }
            Command::CheckRequirements => {
                self.check_requirements().await;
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
            Command::CreatePlaylist {
                provider,
                title,
                description,
                privacy,
                tracks,
            } => {
                let new = NewPlaylist {
                    title: title.trim().to_owned(),
                    description: description.trim().to_owned(),
                    privacy,
                    tracks,
                };
                let answer = self.provider(&provider)?.playlist_create(&new).await;
                let playlist = self.told(&provider, answer)?;
                self.emit(Event::PlaylistCreated(playlist));
                Ok(())
            }
            Command::EditPlaylist {
                playlist,
                title,
                description,
            } => {
                let title = title.map(|title| title.trim().to_owned());
                let description = description.map(|text| text.trim().to_owned());
                if title.is_none() && description.is_none() {
                    return Ok(());
                }
                let provider = self.provider(playlist.provider())?;
                let answer = provider
                    .playlist_edit(&playlist, title.as_deref(), description.as_deref())
                    .await;
                self.told(playlist.provider(), answer)?;
                self.emit(Event::PlaylistEdited {
                    playlist,
                    title,
                    description,
                });
                Ok(())
            }
            Command::DeletePlaylist(playlist) => {
                let provider = self.provider(playlist.provider())?;
                let answer = provider.playlist_delete(&playlist).await;
                self.told(playlist.provider(), answer)?;
                self.emit(Event::PlaylistDeleted(playlist));
                Ok(())
            }
            Command::SetReportPlays(on) => {
                self.change_settings(|settings| settings.playback.report_plays = on);
                Ok(())
            }
        }
    }

    /// Tells the service that the current track has started playing, so
    /// the account's history and the service's suggestions follow, as
    /// they do for its own player.
    ///
    /// Called whenever the engine says it is playing, and tells the
    /// service the first time it does so after a load: once for a track
    /// that started, never for one skipped past before it did, and again
    /// only when the track is loaded again, as on repeat. Nothing is told
    /// unless the user left the setting on and is signed in to a service
    /// that takes it; with the setting off the service is asked nothing.
    ///
    /// It is told from a task of its own, so playback never waits for it,
    /// and a failure is only logged: the listener asked for music.
    fn track_started(&self) {
        let track = {
            let mut state = self.lock();
            let Some(track) = state.play_started() else {
                return;
            };
            let signed_in = matches!(
                state.accounts.get(track.provider()),
                Some(AuthState::SignedIn(_))
            );
            if !state.settings.playback.report_plays || !signed_in {
                return;
            }
            track
        };
        let Some(provider) = self.providers.get(track.provider()) else {
            return;
        };
        if !provider.capabilities().has(Capability::PlayReporting) {
            return;
        }
        let provider = provider.clone();
        tokio::spawn(async move {
            if let Err(error) = provider.report_played(&track).await {
                tracing::debug!(%track, %error, "could not tell the service what was played");
            }
        });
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
                    // Said of a stream the core has stopped since. Taking
                    // "buffering" from it would show a track loading that
                    // nothing will ever load.
                    if engine_state != EngineState::Idle && state.unloaded {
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
                if engine_state == EngineState::Playing {
                    self.track_started();
                }
                // The track has started, so the engine can now be told
                // what follows it, if that is known and settled.
                self.queue_ahead(None);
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
            AudioEvent::Finished => self.track_ended().await,
            AudioEvent::Advanced(url) => {
                /// What the engine moving on by itself means.
                enum Moved {
                    /// It went on to the track the core had queued.
                    AsAsked,
                    /// It went on to something the core has since taken
                    /// back, or never queued.
                    Unasked,
                    /// It has been stopped, or handed another stream,
                    /// since.
                    Stale,
                }
                let moved = {
                    let mut state = self.lock();
                    let state = &mut *state;
                    let following = state.queue.following().map(|track| track.id.clone());
                    // Queued, and not taken back or dropped by a load or
                    // a stop since: the engine did as it was asked.
                    let queued = state
                        .queued_next
                        .take_if(|queued| queued.url == url)
                        .map(|queued| queued.track);
                    let taken_back = state.taken_back.as_deref() == Some(url.as_str());
                    if queued.is_some() && queued == following {
                        let length = state.queue.advance().and_then(|track| track.duration);
                        // As for any other load: an answer on its way for
                        // the track before is not for this one.
                        state.load_generation += 1;
                        state.position = Duration::ZERO;
                        state.duration = length;
                        state.taken_back = None;
                        // The stream was found a while ago. Should it fail
                        // to open, it is looked for afresh once.
                        state.reused_stream = true;
                        Moved::AsAsked
                    } else if queued.is_some() || (taken_back && !state.unloaded) {
                        // The engine went on to a stream as it was being
                        // taken back, and is playing what nobody wants
                        // played: silence it.
                        state.engine_unloaded();
                        let _ = self.engine.stop();
                        Moved::Unasked
                    } else {
                        Moved::Stale
                    }
                };
                match moved {
                    Moved::AsAsked => {
                        tracing::debug!("the engine went straight on to the next track");
                        self.emit(Event::QueueChanged);
                        self.emit_player();
                        // It is playing already, and may never say so.
                        self.track_started();
                        // As after any load: if this is the last track,
                        // find what follows, and find the next stream.
                        self.request_extension(false, Then::Nothing);
                        self.prepare_next();
                    }
                    Moved::Unasked => {
                        tracing::debug!("the engine moved on to a stream that was taken back");
                        self.track_ended().await;
                    }
                    Moved::Stale => {}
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
                    // A failure stops playback: it does not skip to what
                    // the engine had queued. An engine drops that itself
                    // when a stream fails; this makes sure of it. Done
                    // while the state is held, so it cannot stop a stream
                    // loaded since.
                    if !state.unloaded {
                        let _ = self.engine.stop();
                    }
                    state.engine_unloaded();
                    let current = state.queue.current().map(|track| track.id.clone());
                    match current {
                        Some(id) if stale => {
                            // The same play, begun again with another
                            // stream: if it was noted as started, the
                            // load about to be made is noted too.
                            if state.play_noted == Some(state.load_generation) {
                                state.play_noted = Some(state.load_generation + 1);
                            }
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
                self.emit_error(error.to_string());
            }
        }
    }

    /// The current track played to its end and the engine has nothing
    /// loaded: moves on to the track that follows, or waits for more.
    async fn track_ended(&self) {
        let moved = {
            let mut state = self.lock();
            state.queued_next = None;
            let moved = state.queue.advance().is_some();
            if !moved && !state.unloaded {
                // Nothing follows, so nothing may play on, whatever the
                // engine has in hand. Done while the state is held, so it
                // cannot stop a stream loaded since.
                state.engine_unloaded();
                let _ = self.engine.stop();
            }
            moved
        };
        if moved {
            // A failure has already been reported by `load_current`.
            let _ = self.after_cursor_move(true).await;
            return;
        }
        if self.request_extension(false, Then::AdvanceAndWait) {
            // More tracks are on their way; "loading" is shown until they
            // arrive.
            self.emit_player();
        }
    }

    /// Tells the engine which stream plays when the current track ends,
    /// so that it goes from one to the other without a gap.
    ///
    /// This asks nobody for anything: it only hands over a stream that
    /// [`App::prepare_next`] has already found. It does so once the
    /// current track has started and the queue has been left alone, which
    /// is why it is called both when the look ahead is done (with its
    /// `generation`) and when the engine starts playing.
    fn queue_ahead(&self, generation: Option<u64>) {
        let mut state = self.lock();
        let state = &mut *state;
        if generation.is_some_and(|generation| generation != state.ahead_generation)
            || state.ahead_settled != state.ahead_generation
            || state.queued_next.is_some()
            || !matches!(state.status, PlayerStatus::Playing | PlayerStatus::Paused)
        {
            return;
        }
        let Some(track) = state.queue.following() else {
            return;
        };
        let Some(stream) = state.streams.kept(&track.id, track.duration) else {
            return;
        };
        // The engine is told while the state is held, so that what the
        // core believes is queued and what is queued cannot be swapped
        // round by a change to the queue made at the same moment.
        match self.engine.queue_next(Some(&stream)) {
            Ok(()) => {
                tracing::debug!(track = %track.id, "queued behind the current track");
                state.queued_next = Some(QueuedNext {
                    track: track.id.clone(),
                    url: stream.url,
                });
            }
            Err(error) => {
                tracing::debug!(track = %track.id, %error, "could not queue the next stream");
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
            // The engine is stopped below, which drops what it had queued.
            state.engine_unloaded();
            state.loaded = Some((state.load_generation, track.id.clone()));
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
            // Held while the engine is told, so that a stop or another
            // load made at the same moment comes wholly before or after.
            let mut state = self.lock();
            if state.load_generation != generation {
                return Ok(None);
            }
            self.engine.load(&stream, autoplay)?;
            state.unloaded = false;
            state.taken_back = None;
            Ok(Some(reused))
        });
        match result {
            // Something else was asked for at the last moment.
            Ok(None) => Ok(()),
            Ok(Some(reused)) => {
                self.lock().reused_stream = reused;
                // Now that this track has its stream, find the next one's.
                self.prepare_next();
                Ok(())
            }
            Err(error) => {
                self.lock().status = PlayerStatus::Stopped;
                self.emit_player();
                self.emit_error(error.to_string());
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
            // The track that follows may be another now: what the engine
            // was told to play next is taken back at once, not after the
            // wait, and handed over again when the queue has settled.
            if let Some(queued) = state.queued_next.take() {
                // Remembered, because the engine may have gone on to it a
                // moment ago and not yet have said so.
                state.taken_back = Some(queued.url);
                if let Err(error) = self.engine.queue_next(None) {
                    tracing::debug!(%error, "could not take back the queued stream");
                }
            }
            (state.ahead_generation, state.ahead_delay)
        };
        let app = self.clone();
        tokio::spawn(async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let next = {
                let mut state = app.lock();
                if state.ahead_generation != generation {
                    return;
                }
                state.ahead_settled = generation;
                if state.status == PlayerStatus::Stopped {
                    return;
                }
                state
                    .queue
                    .upcoming()
                    .filter(|track| !state.streams.has(&track.id, track.duration))
                    .cloned()
            };
            if let Some(next) = next
                && let Err(error) = app.stream_for(&next).await
            {
                tracing::debug!(track = %next.id, %error, "could not find the next stream ahead of time");
            }
            app.queue_ahead(Some(generation));
        });
    }

    async fn resolve(&self, track: &Track) -> Result<StreamDescriptor, CoreError> {
        let provider = self.provider(track.id.provider())?;
        let options = {
            let state = self.lock();
            ResolveOptions {
                quality: state.settings.playback.audio_quality,
                as_account: state.settings.playback.signed_in_streams,
                ..ResolveOptions::default()
            }
        };
        tracing::debug!(
            track = %track.id,
            quality = ?options.quality,
            as_account = options.as_account,
            "asking for the stream"
        );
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
                state.engine_unloaded();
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
            LinkTarget::Podcast(id) => self.show_page(PageRef::Podcast(id)),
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
                self.emit_error(format!("could not find more to play: {error}"));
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

    /// Tells listeners of a failure, and keeps it for the window while
    /// there has not been one to show it.
    fn emit_error(&self, message: String) {
        // Held while the event is sent, so that the window's first
        // receiver either finds this in the list or hears it, not both.
        let mut early = self
            .early_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(kept) = early.as_mut()
            && kept.len() < EARLY_ERRORS
        {
            kept.push(message.clone());
        }
        self.emit(Event::Error(message));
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
            // The quality nobody chose is left unsaid.
            let quality = match options.quality {
                AudioQuality::Low => "@low",
                AudioQuality::Normal => "",
                AudioQuality::High => "@high",
            };
            self.asked
                .lock()
                .expect("not poisoned")
                .push(format!("{}{how}{quality}", track.raw()));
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

    /// A provider that notes every prefix it is asked to complete, and
    /// answers each with the prefix and an "s".
    struct Completing {
        id: ProviderId,
        asked: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Provider for Completing {
        fn id(&self) -> &ProviderId {
            &self.id
        }

        fn display_name(&self) -> &str {
            "Completing"
        }

        fn capabilities(&self) -> azmusic_provider::Capabilities {
            azmusic_provider::Capabilities::none().with(Capability::SearchSuggestions)
        }

        async fn playback(
            &self,
            track: &TrackId,
            _: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            Err(ProviderError::NotFound(track.to_string()))
        }

        async fn search_suggestions(
            &self,
            prefix: &str,
        ) -> azmusic_provider::Result<Vec<SearchSuggestion>> {
            self.asked
                .lock()
                .expect("not poisoned")
                .push(prefix.to_owned());
            Ok(vec![SearchSuggestion::marking(
                format!("{prefix}s"),
                prefix,
            )])
        }
    }

    #[tokio::test]
    async fn suggestions_come_from_the_provider_and_nothing_typed_asks_nothing() {
        let id = ProviderId::new("completing").expect("static id is valid");
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let provider = Completing {
            id: id.clone(),
            asked: asked.clone(),
        };
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );

        for nothing in ["", "   ", "\t"] {
            let found = app.search_suggestions(&id, nothing).await;
            assert_eq!(found.expect("not an error"), [], "{nothing:?}");
        }
        assert!(asked.lock().expect("not poisoned").is_empty());

        // What was typed reaches the provider as it was typed: a space
        // after a word is the start of the next one.
        let found = app
            .search_suggestions(&id, "lantern ")
            .await
            .expect("suggestions");
        assert_eq!(found[0].query, "lantern s");
        assert_eq!(*asked.lock().expect("not poisoned"), ["lantern "]);

        let stranger = ProviderId::new("someone-else").expect("static id is valid");
        assert!(matches!(
            app.search_suggestions(&stranger, "lan").await,
            Err(CoreError::UnknownProvider(_))
        ));
    }

    #[tokio::test]
    async fn a_provider_without_suggestions_says_so() {
        // The awkward provider says it can do all the fake one can, and
        // answers only some of it.
        let (fx, _gate) = Fixture::awkward(None, false);
        let provider = fx.tracks[0].id.provider().clone();
        assert!(matches!(
            fx.app.search_suggestions(&provider, "lan").await,
            Err(CoreError::Provider(ProviderError::Unsupported(
                Capability::SearchSuggestions
            )))
        ));
        // The made-up catalogue has some, which is what `--demo` shows.
        let fx = Fixture::new();
        let found = fx
            .app
            .search_suggestions(&provider, "lan")
            .await
            .expect("suggestions");
        assert_eq!(found[0].query, "Lantern Song");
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
    async fn switching_a_plugin_on_keeps_what_it_asked_for() {
        let mut fx = Fixture::new();
        fx.send(Command::SetPlugins(vec![PluginInfo {
            id: "lyrics".into(),
            permissions: vec!["player".into(), "network:lrclib.net".into()],
            ..PluginInfo::default()
        }]))
        .await;
        fx.send(Command::SetPluginEnabled {
            id: "lyrics".into(),
            enabled: true,
        })
        .await;
        let plugins = fx.app.settings().plugins;
        assert_eq!(plugins.enabled, ["lyrics"]);
        assert_eq!(plugins.granted["lyrics"], ["player", "network:lrclib.net"]);
        fx.send(Command::SetPluginEnabled {
            id: "lyrics".into(),
            enabled: false,
        })
        .await;
        let plugins = fx.app.settings().plugins;
        assert!(plugins.enabled.is_empty() && plugins.granted.is_empty());
    }

    #[tokio::test]
    async fn a_shipped_plugin_is_offered_until_it_runs_or_is_declined() {
        let mut fx = Fixture::new();
        let lyrics = PluginInfo {
            id: "lyrics-overlay".into(),
            first_party: true,
            provides: vec![crate::LYRICS_ROLE.into()],
            permissions: vec!["player".into()],
            ..PluginInfo::default()
        };
        assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
        fx.send(Command::SetPlugins(vec![lyrics.clone()])).await;
        let offer = fx.app.plugin_offer(crate::LYRICS_ROLE);
        assert_eq!(offer.map(|plugin| plugin.id), Some("lyrics-overlay".into()));

        // Turned down for good: kept in the settings, and said once.
        let mut events = fx.app.subscribe();
        let decline = |declined| Command::SetOfferDeclined {
            role: crate::LYRICS_ROLE.into(),
            declined,
        };
        fx.send(decline(true)).await;
        fx.send(decline(true)).await;
        assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
        assert!(
            events.try_recv().is_err(),
            "declining twice changes nothing"
        );
        assert_eq!(fx.app.settings().plugins.declined_offers, ["lyrics"]);
        assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
        // The plugin can still be switched on, where the settings list it.
        fx.send(Command::SetPluginEnabled {
            id: "lyrics-overlay".into(),
            enabled: true,
        })
        .await;
        assert_eq!(
            fx.app.settings().plugins.granted["lyrics-overlay"],
            ["player"]
        );
        assert_eq!(fx.app.settings().plugins.declined_offers, ["lyrics"]);

        // Offered again, and gone by itself once the plugin runs.
        fx.send(decline(false)).await;
        assert!(fx.app.settings().plugins.declined_offers.is_empty());
        assert!(fx.app.plugin_offer(crate::LYRICS_ROLE).is_some());
        fx.send(Command::SetPlugins(vec![PluginInfo {
            enabled: true,
            running: true,
            ..lyrics
        }]))
        .await;
        assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
    }

    #[tokio::test]
    async fn a_plugin_that_stops_takes_its_widgets_with_it() {
        let mut fx = Fixture::new();
        let running = PluginInfo {
            id: "timer".into(),
            running: true,
            ..PluginInfo::default()
        };
        fx.send(Command::SetPlugins(vec![running.clone()])).await;
        fx.send(Command::SetPluginWidgets {
            plugin: "timer".into(),
            slot: PluginSlot::Sidebar,
            widgets: vec![PluginWidget::Text("20 minutes".into())],
        })
        .await;
        assert_eq!(fx.app.plugin_widgets(PluginSlot::Sidebar).len(), 1);
        assert!(fx.app.plugin_widgets(PluginSlot::Overlay).is_empty());

        let mut events = fx.app.subscribe();
        fx.send(Command::SetPlugins(vec![PluginInfo {
            running: false,
            ..running
        }]))
        .await;
        assert!(fx.app.plugin_widgets(PluginSlot::Sidebar).is_empty());
        assert_eq!(events.try_recv(), Ok(Event::PluginsChanged));
        assert_eq!(
            events.try_recv(),
            Ok(Event::PluginWidgetsChanged(PluginSlot::Sidebar))
        );

        // What a stopped plugin still sends, or one nobody has heard of,
        // is not kept: nothing would take it away again.
        for plugin in ["timer", "unheard-of"] {
            fx.send(Command::SetPluginWidgets {
                plugin: plugin.into(),
                slot: PluginSlot::Overlay,
                widgets: vec![PluginWidget::Text("late".into())],
            })
            .await;
        }
        assert!(fx.app.plugin_widgets(PluginSlot::Overlay).is_empty());
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_discord_settings_and_how_it_stands_are_kept() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        assert_eq!(fx.app.discord(), DiscordState::Unavailable(String::new()));
        assert!(!fx.app.settings().discord.enabled);

        let mut discord = fx.app.settings().discord;
        discord.enabled = true;
        discord.show_buttons = false;
        fx.send(Command::SetDiscord(discord.clone())).await;
        assert_eq!(fx.app.settings().discord, discord);
        assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
        // Telling it what it already has is not a change.
        fx.send(Command::SetDiscord(discord)).await;
        assert!(events.try_recv().is_err());

        fx.send(Command::SetDiscordState(DiscordState::Searching))
            .await;
        fx.send(Command::SetDiscordState(DiscordState::Searching))
            .await;
        assert_eq!(events.try_recv(), Ok(Event::DiscordChanged));
        assert!(events.try_recv().is_err(), "the same again is not news");
        assert_eq!(fx.app.discord(), DiscordState::Searching);

        // An import brings the old application's choice with it.
        let mut imported = Settings::default();
        imported.discord.enabled = false;
        imported.discord.hide_listening = true;
        fx.send(Command::SetAudioQuality(AudioQuality::High)).await;
        fx.send(Command::ImportSettings(Box::new(imported))).await;
        let kept = fx.app.settings().discord;
        assert!(!kept.enabled && kept.hide_listening);
        // The old application had no audio quality of its own to bring,
        // so the one chosen here stays, with the rest of the playback
        // settings.
        assert_eq!(fx.app.settings().playback.audio_quality, AudioQuality::High);
    }

    #[tokio::test]
    async fn a_tracks_web_address_comes_from_its_provider() {
        let fx = Fixture::new();
        let known: TrackId = "fake:t1".parse().expect("valid id");
        assert_eq!(
            fx.app.track_url(&known).as_deref(),
            Some("https://fake.example/track/t1")
        );
        let elsewhere: TrackId = "nowhere:t1".parse().expect("valid id");
        assert_eq!(fx.app.track_url(&elsewhere), None);
    }

    #[tokio::test]
    async fn update_requests_and_progress_are_passed_on() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        assert_eq!(fx.app.update(), UpdateState::Unsupported);
        fx.send(Command::CheckForUpdate).await;
        fx.send(Command::SetUpdateState(UpdateState::Checking))
            .await;
        fx.send(Command::SetUpdateState(UpdateState::Checking))
            .await;
        fx.send(Command::InstallUpdate).await;
        fx.send(Command::Restart).await;
        assert_eq!(events.try_recv(), Ok(Event::UpdateCheckRequested));
        assert_eq!(events.try_recv(), Ok(Event::UpdateChanged));
        assert_eq!(events.try_recv(), Ok(Event::UpdateInstallRequested));
        assert_eq!(events.try_recv(), Ok(Event::RestartRequested));
        assert_eq!(fx.app.update(), UpdateState::Checking);
    }

    /// A resolver whose one requirement is whatever the test last put in.
    struct Needs(Mutex<Requirement>);

    #[async_trait::async_trait]
    impl azmusic_provider::StreamResolver for Needs {
        fn name(&self) -> &str {
            "needs"
        }

        async fn requirements(&self) -> Vec<Requirement> {
            vec![self.0.lock().expect("not poisoned").clone()]
        }

        async fn resolve(
            &self,
            track: &TrackId,
            _: &ResolveOptions,
        ) -> Result<StreamDescriptor, ProviderError> {
            Err(ProviderError::NotFound(track.to_string()))
        }
    }

    #[tokio::test]
    async fn what_a_provider_needs_is_kept_and_a_change_is_told() {
        use azmusic_provider::RequirementState;

        let missing = Requirement {
            name: "some-program".into(),
            purpose: "finds the audio".into(),
            state: RequirementState::Missing,
            version: None,
            location: None,
            note: None,
            advice: "Install some-program.".into(),
        };
        let needs = Arc::new(Needs(Mutex::new(missing.clone())));
        let provider = FakeProvider::new().with_requirements_of(needs.clone());
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let mut events = app.subscribe();
        // Nothing is known until somebody has looked.
        assert_eq!(app.requirements(), None);

        app.check_requirements().await;
        assert_eq!(app.requirements(), Some(vec![missing.clone()]));
        assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));

        // Looking again and finding the same says nothing.
        app.dispatch(Command::CheckRequirements).await.unwrap();
        assert!(events.try_recv().is_err());

        // The user installed it and asked for another look.
        let found = Requirement {
            state: RequirementState::Ok,
            version: Some("1.0".into()),
            advice: String::new(),
            ..missing
        };
        *needs.0.lock().unwrap() = found.clone();
        app.dispatch(Command::CheckRequirements).await.unwrap();
        assert_eq!(app.requirements(), Some(vec![found]));
        assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));
    }

    #[tokio::test]
    async fn a_provider_that_needs_nothing_is_known_to_need_nothing() {
        let fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.app.check_requirements().await;
        // Looked at, and nothing is needed: not the same as not looked at.
        assert_eq!(fx.app.requirements(), Some(Vec::new()));
        assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));
        assert_eq!(fx.app.audio_engine(), "none: no sound is made");
    }

    #[tokio::test]
    async fn window_requests_are_passed_on_to_listeners() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::ShowWindow(None)).await;
        fx.send(Command::ToggleWindow).await;
        fx.send(Command::Quit).await;
        assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested(None)));
        assert_eq!(events.try_recv(), Ok(Event::ToggleWindowRequested));
        assert_eq!(events.try_recv(), Ok(Event::QuitRequested));
    }

    #[tokio::test]
    async fn a_request_for_the_window_carries_its_activation_token() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        let token = ActivationToken::new("token-from-the-launcher");
        assert!(token.is_some());
        fx.send(Command::ShowWindow(token.clone())).await;
        assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested(token)));
    }

    #[tokio::test]
    async fn a_client_can_report_a_failure_in_words() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::ReportError(
            "the autostart file is read-only".into(),
        ))
        .await;
        assert_eq!(
            events.try_recv(),
            Ok(Event::Error("the autostart file is read-only".into()))
        );
    }

    #[tokio::test]
    async fn a_play_that_starts_as_the_queue_moves_on_is_the_loaded_tracks() {
        // Next moves the queue on and begins the load a moment later. A
        // track whose first "playing" arrives in between has started, and
        // it is not the one the queue now points at.
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks {
            tracks: tracks.clone(),
            start: 0,
        })
        .await;
        let mut state = fx.app.lock();
        state.status = PlayerStatus::Playing;
        state.play_noted = None;
        state.queue.advance();
        assert_ne!(
            state.queue.current().map(|track| &track.id),
            Some(&tracks[0].id)
        );
        assert_eq!(state.play_started(), Some(tracks[0].id.clone()));
        assert_eq!(state.play_started(), None, "and once only");
    }

    #[tokio::test]
    async fn a_failure_from_before_the_window_is_kept_for_it_once() {
        let mut fx = Fixture::new();
        // Another client was listening all along; the window was not.
        let mut other = fx.app.subscribe();
        fx.send(Command::ReportError("the login entry is read-only".into()))
            .await;
        assert!(matches!(other.try_recv(), Ok(Event::Error(_))));

        let (mut window, early) = fx.app.subscribe_from_the_start();
        assert_eq!(early, ["the login entry is read-only"]);
        assert!(window.try_recv().is_err(), "and it is not heard twice");

        // From then on a failure is an event and nothing is kept.
        fx.send(Command::ReportError("a later one".into())).await;
        assert_eq!(window.try_recv(), Ok(Event::Error("a later one".into())));
        let (_, early) = fx.app.subscribe_from_the_start();
        assert!(early.is_empty());
    }

    #[tokio::test]
    async fn only_the_first_few_early_failures_are_kept() {
        let mut fx = Fixture::new();
        for number in 0..EARLY_ERRORS + 5 {
            fx.send(Command::ReportError(format!("failure {number}")))
                .await;
        }
        let (_, early) = fx.app.subscribe_from_the_start();
        assert_eq!(early.len(), EARLY_ERRORS);
        assert_eq!(early[0], "failure 0");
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

        // An import leaves the playback settings alone, and what the old
        // app knew nothing of: the update setting, and the plugins that
        // are on with what was agreed for each.
        let mut general = fx.app.settings().general;
        general.check_for_updates = false;
        fx.app
            .dispatch(Command::SetGeneral(general))
            .await
            .expect("set");
        fx.app
            .dispatch(Command::SetPluginEnabled {
                id: "scrobbler".into(),
                enabled: true,
            })
            .await
            .expect("enabled");
        let mut imported = Settings::default();
        imported.general.start_minimized = true;
        imported.playback.volume = 1.0;
        imported.plugins.enabled = vec!["sleep-timer".into(), "scrobbler".into()];
        fx.app
            .dispatch(Command::ImportSettings(Box::new(imported)))
            .await
            .expect("imported");
        let settings = fx.app.settings();
        assert!(settings.general.start_minimized);
        assert!(!settings.general.check_for_updates);
        assert_eq!(settings.playback.volume, 0.4);
        assert_eq!(settings.appearance.theme, "system");
        assert_eq!(settings.plugins.enabled, ["scrobbler", "sleep-timer"]);
        // The imported one has not been agreed to, so it does not run yet.
        assert!(settings.plugins.granted.contains_key("scrobbler"));
        assert!(!settings.plugins.granted.contains_key("sleep-timer"));
        while events.try_recv().is_ok() {}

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

    #[tokio::test]
    async fn a_change_of_quality_holds_from_the_next_track_loaded() {
        let mut fx = playing_ahead(3).await;
        assert_eq!(
            fx.app.settings().playback.audio_quality,
            AudioQuality::Normal
        );
        assert_eq!(fx.asked(), ["t1", "t2"]);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

        // The stream the engine was to play next was found at the old
        // quality: it is taken back at once. The track that is playing
        // plays on.
        let mut events = fx.app.subscribe();
        fx.app
            .dispatch(Command::SetAudioQuality(AudioQuality::High))
            .await
            .expect("command succeeds");
        assert_eq!(fx.engine.queued_url(), None);
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.app.settings().playback.audio_quality, AudioQuality::High);
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(heard.contains(&Event::SettingsChanged), "{heard:?}");

        // The track that follows is found again, at the new quality, and
        // handed over. The playing one is never asked about again.
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t2@high"]);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.playing().as_deref(), Some("t1"));

        // Moving on plays that stream, and looks one further ahead.
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.asked(), ["t1", "t2", "t2@high", "t3@high"]);

        // The first track's stream was found at the old quality and is
        // not kept: going back to it asks afresh.
        fx.send(Command::Previous).await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t1"));
        assert_eq!(fx.asked()[4..], ["t1@high"], "{:?}", fx.asked());

        // Choosing what is already chosen changes nothing and asks nothing.
        let asked = fx.asked().len();
        let mut events = fx.app.subscribe();
        fx.send(Command::SetAudioQuality(AudioQuality::High)).await;
        fx.settle().await;
        assert!(events.try_recv().is_err());
        assert_eq!(fx.asked().len(), asked);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    }

    #[tokio::test(start_paused = true)]
    async fn trying_each_quality_in_turn_asks_once_and_only_about_the_next_track() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..5].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2"]);

        // Someone clicking through the choices, quicker than the wait.
        for quality in [AudioQuality::Low, AudioQuality::High, AudioQuality::Low] {
            fx.send(Command::SetAudioQuality(quality)).await;
            tokio::time::sleep(AHEAD_DELAY / 10).await;
            fx.settle().await;
        }
        assert_eq!(fx.asked(), ["t1", "t2"], "not while it is still changing");
        assert_eq!(fx.engine.queued_url(), None, "nor is the old one played");

        tokio::time::sleep(AHEAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t2@low"]);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        // And however long it is left, nothing more of the queue.
        tokio::time::sleep(Duration::from_secs(600)).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t2@low"]);
    }

    #[tokio::test]
    async fn a_track_being_found_when_the_quality_changes_is_not_asked_about_twice() {
        // The first track's stream is slow to find.
        let (mut fx, gate) = Fixture::awkward(Some(0), false);
        let tracks = fx.tracks[..2].to_vec();
        let app = fx.app.clone();
        let play =
            tokio::spawn(
                async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await },
            );
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1"]);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        // The load under way is left to finish as it began. Only the
        // track after it is asked about at the new quality.
        fx.send(Command::SetAudioQuality(AudioQuality::Low)).await;
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2@low"]);
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

        gate.notify_one();
        play.await
            .expect("not cancelled")
            .expect("command succeeds");
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.asked(), ["t1", "t2@low"]);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    }

    #[tokio::test]
    async fn the_browsers_to_sign_in_from_are_the_providers_to_say() {
        let mut fx = Fixture::new();
        let provider = fx.tracks[0].id.provider().clone();
        let browsers = fx.app.sign_in_browsers(&provider).await;
        let ids: Vec<&str> = browsers.iter().map(|browser| browser.id.as_str()).collect();
        assert_eq!(
            ids,
            [FakeProvider::BROWSER, FakeProvider::BROWSER_SIGNED_OUT]
        );
        let nowhere = ProviderId::new("nowhere").expect("valid id");
        assert_eq!(fx.app.sign_in_browsers(&nowhere).await, Vec::new());

        // One that is not signed in: the failure goes to whoever asked,
        // and nobody is signed in.
        let signed_out = Command::SignIn {
            provider: provider.clone(),
            credentials: Credentials::Browser(FakeProvider::BROWSER_SIGNED_OUT.to_owned()),
        };
        let error = fx.app.dispatch(signed_out).await.expect_err("refused");
        assert!(error.to_string().contains("not signed in"), "{error}");
        assert_eq!(fx.app.account(&provider), AuthState::SignedOut);

        // One that is: signed in, and everyone hears of it.
        let mut events = fx.app.subscribe();
        fx.send(Command::SignIn {
            provider: provider.clone(),
            credentials: Credentials::Browser(FakeProvider::BROWSER.to_owned()),
        })
        .await;
        assert!(matches!(fx.app.account(&provider), AuthState::SignedIn(_)));
        assert_eq!(
            events.try_recv(),
            Ok(Event::AccountChanged(provider.clone()))
        );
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

    /// Plays the first `count` tracks from the first, and waits until the
    /// stream that follows has been found and handed to the engine.
    async fn playing_ahead(count: usize) -> Fixture {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        let tracks = fx.tracks[..count].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        fx
    }

    #[tokio::test]
    async fn the_engine_goes_on_to_the_next_track_by_itself() {
        let mut fx = playing_ahead(3).await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        assert_eq!(fx.asked(), ["t1", "t2"]);

        let mut events = fx.app.subscribe();
        fx.engine.finish();
        fx.pump().await;
        // The cursor moved once, and the engine was not handed the stream
        // again: it was already playing it.
        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.queue_index, Some(1));
        assert_eq!(snapshot.status, PlayerStatus::Playing);
        assert_eq!(snapshot.position, Duration::ZERO);
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
        // Listeners hear of it as of any other change of track, and never
        // that playback stopped or a track was loading in between.
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(heard.first(), Some(&Event::QueueChanged), "{heard:?}");
        assert_eq!(
            heard
                .iter()
                .filter(|event| **event == Event::QueueChanged)
                .count(),
            1
        );
        let players: Vec<&PlayerSnapshot> = heard
            .iter()
            .filter_map(|event| match event {
                Event::Player(snapshot) => Some(&**snapshot),
                _ => None,
            })
            .collect();
        assert!(!players.is_empty(), "{heard:?}");
        for snapshot in players {
            assert_eq!(snapshot.status, PlayerStatus::Playing);
            assert_eq!(
                snapshot.track.as_ref().map(|track| track.id.raw()),
                Some("t2")
            );
        }

        // One stream further ahead is found and queued, and no more.
        fx.settle().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t3"));
        assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
    }

    #[tokio::test]
    async fn the_last_track_has_nothing_queued_behind_it_and_ends() {
        let mut fx = playing_ahead(2).await;
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.engine.queued_url(), None);

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.app.snapshot().queue_index, Some(1));
        assert_eq!(fx.engine.loaded_url(), None);
    }

    #[tokio::test]
    async fn a_change_to_the_queue_replaces_what_the_engine_had_queued() {
        let mut fx = playing_ahead(3).await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

        // Taken back at once, before the new track's stream is found.
        fx.send(Command::PlayNext(fx.tracks[3].clone())).await;
        assert_eq!(fx.engine.queued_url(), None);
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t4"));

        fx.send(Command::RemoveFromQueue(1)).await;
        assert_eq!(fx.engine.queued_url(), None);
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

        fx.send(Command::MoveInQueue { from: 2, to: 1 }).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));

        // Shuffling mixes what follows; whatever comes first is queued.
        fx.send(Command::SetShuffle(true)).await;
        assert_eq!(fx.engine.queued_url(), None);
        fx.settle().await;
        let next = fx.queue_ids()[1].clone();
        assert_eq!(fx.engine.queued_url(), Some(format!("fake://{next}")));

        // And the engine goes on to that one.
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.playing(), Some(next.clone()));
        assert_eq!(fx.engine.loaded_url(), Some(format!("fake://{next}")));

        fx.send(Command::ClearQueue).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url(), None);
        assert_eq!(fx.asked().len(), 4, "{:?}", fx.asked());
    }

    #[tokio::test]
    async fn tracks_fetched_for_the_end_of_the_queue_are_queued_in_the_engine() {
        let mut fx = Fixture::new();
        fx.send(Command::SetAutoplay(true)).await;
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        fx.settle().await;
        let ids = fx.queue_ids();
        assert!(ids.len() > 1, "{ids:?}");
        assert_eq!(fx.engine.queued_url(), Some(format!("fake://{}", ids[1])));
    }

    #[tokio::test]
    async fn repeating_one_track_queues_it_behind_itself() {
        let mut fx = playing_ahead(2).await;
        fx.send(Command::SetRepeat(RepeatMode::One)).await;
        assert_eq!(fx.engine.queued_url(), None, "t2 no longer follows");
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));

        for _ in 0..3 {
            fx.engine.finish();
            fx.pump().await;
            assert_eq!(fx.app.snapshot().queue_index, Some(0));
            assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
            assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
            fx.settle().await;
            assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));
        }
        assert_eq!(fx.asked(), ["t1", "t2"]);

        // Repeating the whole queue makes the first track follow the last.
        fx.send(Command::SetRepeat(RepeatMode::All)).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));
    }

    #[tokio::test]
    async fn a_hand_over_heard_of_after_a_jump_changes_nothing() {
        let mut fx = playing_ahead(4).await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

        // The engine went on to t2 just as the user chose t4: its word of
        // it arrives after t4 was loaded over it.
        fx.app
            .dispatch(Command::JumpTo(3))
            .await
            .expect("command succeeds");
        fx.app
            .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
            .await;
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t4"));
        assert_eq!(fx.app.snapshot().queue_index, Some(3));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t4"));
        assert_eq!(fx.engine.queued_url(), None, "t4 is the last track");

        // The same after a stop.
        fx.send(Command::JumpTo(0)).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        fx.send(Command::Stop).await;
        fx.app
            .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
            .await;
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.app.snapshot().queue_index, Some(0));
        assert_eq!(fx.engine.loaded_url(), None);
    }

    #[tokio::test]
    async fn an_engine_that_went_on_to_a_stream_taken_back_is_put_right() {
        let mut fx = playing_ahead(3).await;
        // t2 is taken out as t1 ends: the engine was already on its way
        // into it.
        fx.send(Command::RemoveFromQueue(1)).await;
        assert_eq!(fx.queue_ids(), ["t1", "t3"]);
        fx.app
            .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
            .await;
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t3"));
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t3"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

        // With nothing left to follow, playback ends.
        let mut fx = playing_ahead(2).await;
        fx.send(Command::RemoveFromQueue(1)).await;
        fx.app
            .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
            .await;
        // What the engine said of the unwanted stream before it was
        // stopped must not show as a track loading.
        fx.app
            .on_audio_event(AudioEvent::State(EngineState::Buffering))
            .await;
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.engine.loaded_url(), None);
    }

    #[tokio::test]
    async fn a_queued_stream_that_fails_is_looked_for_again_and_never_skipped() {
        let mut fx = playing_ahead(3).await;
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.asked(), ["t1", "t2"]);

        // The stream found ahead of time no longer opens: asked for once
        // more, for the same track.
        let mut events = fx.app.subscribe();
        let refused = || AudioEvent::Failed(AudioError::Stream("refused".into()));
        fx.app.on_audio_event(refused()).await;
        fx.pump().await;
        assert_eq!(fx.asked(), ["t1", "t2", "t2"]);
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }

        // Failing again stops playback on that track.
        fx.app.on_audio_event(refused()).await;
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.app.snapshot().queue_index, Some(1));
        assert_eq!(fx.engine.loaded_url(), None);
        assert_eq!(fx.engine.queued_url(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_queued_in_the_engine_until_the_queue_is_left_alone() {
        let (mut fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..4].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url(), None);
        tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

        // Each change takes the queued stream back at once and puts off
        // handing over the next.
        fx.send(Command::RemoveFromQueue(1)).await;
        assert_eq!(fx.engine.queued_url(), None);
        tokio::time::sleep(AHEAD_DELAY / 2).await;
        fx.send(Command::Pause).await;
        fx.send(Command::Play).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url(), None, "the queue has not settled");
        tokio::time::sleep(AHEAD_DELAY).await;
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));
        assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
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
    async fn a_podcast_is_a_page_and_its_episodes_play_as_tracks_do() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::OpenLink("https://fake.example/podcast/pc1".into()))
            .await;
        let Ok(Event::OpenPageRequested(PageRef::Podcast(id))) = events.try_recv() else {
            panic!("the podcast was asked for");
        };
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);

        let (podcast, episodes) = fx.app.podcast(&id).await.expect("the podcast opens");
        assert_eq!(podcast.title, "Signal and Noise");
        assert!(episodes.len() > 1);
        // An episode is a track to the queue: a long one, with whoever
        // makes the show where a song has its artist.
        let tracks: Vec<Track> = episodes.iter().map(|e| e.track.clone()).collect();
        let first = tracks[0].clone();
        assert!(
            first
                .duration
                .is_some_and(|length| length.as_secs() > 30 * 60)
        );
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.track.as_ref().map(|t| &t.id), Some(&first.id));
        assert_eq!(snapshot.queue_len, episodes.len());

        let other = PodcastId::new(ProviderId::new("nobody").unwrap(), "pc1").unwrap();
        assert!(matches!(
            fx.app.podcast(&other).await,
            Err(CoreError::UnknownProvider(_))
        ));
    }

    #[tokio::test]
    async fn comments_are_read_through_the_app_a_part_at_a_time() {
        let fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        assert!(fx.app.can(&fake, Capability::Comments));
        let track = TrackId::new(fake.clone(), "t1").unwrap();

        let first = fx.app.comments(&track, None).await.expect("comments");
        assert_eq!(first.total.as_deref(), Some("47"));
        assert_eq!(first.comments.len(), 20);
        let more = first.more.as_deref().expect("there are more");
        let next = fx.app.comments(&track, Some(more)).await.expect("more");
        assert_eq!(next.comments.len(), 20);
        assert_ne!(next.comments[0].id, first.comments[0].id);

        // A track nobody wrote under has none, which is not a failure.
        let quiet = TrackId::new(fake, "t3").unwrap();
        let none = fx.app.comments(&quiet, None).await.expect("no comments");
        assert!(none.comments.is_empty());
        assert_eq!(none.more, None);

        let other = TrackId::new(ProviderId::new("nobody").unwrap(), "t1").unwrap();
        assert!(matches!(
            fx.app.comments(&other, None).await,
            Err(CoreError::UnknownProvider(_))
        ));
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
    async fn moods_and_genres_are_read_through_the_app() {
        let fx = Fixture::new();
        let fake = ProviderId::new("fake").unwrap();
        assert!(fx.app.can(&fake, Capability::Moods));
        let list = fx.app.moods(&fake).await.expect("the list opens");
        assert_eq!(list.shelves.len(), 2);
        let Some(Item::Category(first)) = list.shelves[0].items.first() else {
            panic!("a mood");
        };
        let page = fx.app.category(&first.id).await.expect("a mood opens");
        assert_eq!(page.title, first.title);
        let Some(Item::Playlist(playlist)) = page.shelves[0].items.first() else {
            panic!("a playlist");
        };
        let (opened, tracks) = fx.app.playlist(&playlist.id).await.expect("it opens");
        assert_eq!(&opened, playlist);
        assert!(!tracks.is_empty());

        let elsewhere: CategoryId = "nowhere:chill".parse().unwrap();
        assert!(matches!(
            fx.app.category(&elsewhere).await,
            Err(CoreError::UnknownProvider(_))
        ));
    }

    #[tokio::test]
    async fn the_services_lyrics_are_read_through_the_app() {
        let fx = Fixture::new();
        let lyrics = fx.app.lyrics(&fx.tracks[0].id).await.expect("it answers");
        assert_eq!(
            lyrics.map(|lyrics| lyrics.source).as_deref(),
            Some("Source: Fake Music")
        );
        assert_eq!(fx.app.lyrics(&fx.tracks[2].id).await.unwrap(), None);

        let foreign: TrackId = "someone-else:t1".parse().unwrap();
        assert!(matches!(
            fx.app.lyrics(&foreign).await,
            Err(CoreError::UnknownProvider(_))
        ));
    }

    /// A provider with no moods and genres, which fails the test if it is
    /// asked for them all the same.
    struct Moodless(ProviderId);

    #[async_trait::async_trait]
    impl Provider for Moodless {
        fn id(&self) -> &ProviderId {
            &self.0
        }

        fn display_name(&self) -> &str {
            "Moodless"
        }

        fn capabilities(&self) -> azmusic_provider::Capabilities {
            azmusic_provider::Capabilities::none().with(Capability::Explore)
        }

        async fn playback(
            &self,
            track: &TrackId,
            _: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            Err(ProviderError::NotFound(track.to_string()))
        }

        async fn moods(&self) -> azmusic_provider::Result<Page> {
            panic!("asked for moods it does not advertise");
        }

        async fn category(&self, _: &CategoryId) -> azmusic_provider::Result<Page> {
            panic!("asked for a mood it does not advertise");
        }
    }

    #[tokio::test]
    async fn a_provider_without_moods_is_not_asked_for_them() {
        let id = ProviderId::new("moodless").unwrap();
        let provider = Arc::new(Moodless(id.clone())) as Arc<dyn Provider>;
        let app = App::new([provider], Arc::new(NullEngine::new()));
        assert!(!app.can(&id, Capability::Moods));
        let unsupported = |result: Result<Page, CoreError>| {
            matches!(
                result,
                Err(CoreError::Provider(ProviderError::Unsupported(
                    Capability::Moods
                )))
            )
        };
        assert!(unsupported(app.moods(&id).await));
        let category = CategoryId::new(id, "chill").unwrap();
        assert!(unsupported(app.category(&category).await));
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

    impl Fixture {
        /// A fixture with somebody signed in, and the fake service behind
        /// it, to see what the service was told.
        async fn signed_in() -> (Self, FakeProvider) {
            let provider = FakeProvider::new();
            let service = provider.clone();
            let tracks = provider.tracks().to_vec();
            let engine = Arc::new(NullEngine::new());
            let audio = engine.subscribe();
            let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
            app.set_delays(Duration::ZERO, Duration::ZERO);
            let mut settings = Settings::default();
            settings.playback.autoplay = false;
            app.restore(settings);
            let mut fixture = Self {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            };
            fixture
                .send(Command::SignIn {
                    provider: service.id().clone(),
                    credentials: FakeProvider::credentials(),
                })
                .await;
            (fixture, service)
        }
    }

    /// What the fake service was told was played, by the tracks' names.
    fn told(service: &FakeProvider) -> Vec<String> {
        service
            .played()
            .iter()
            .map(|track| track.raw().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn the_service_is_told_once_for_each_track_that_starts() {
        let (mut fx, service) = Fixture::signed_in().await;
        assert!(fx.app.settings().playback.report_plays, "on unless chosen");
        let tracks = fx.tracks[..3].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1"]);

        // Pausing and resuming, and seeking, are the same play.
        fx.send(Command::Pause).await;
        fx.send(Command::Play).await;
        fx.send(Command::TogglePlayPause).await;
        fx.send(Command::TogglePlayPause).await;
        fx.send(Command::Seek(Duration::from_secs(30))).await;
        // So is going back to the start of the track.
        fx.send(Command::Previous).await;
        // And so is the engine saying again that it plays, as it does
        // when it has waited for more of the stream.
        fx.app
            .on_audio_event(AudioEvent::State(EngineState::Buffering))
            .await;
        fx.app
            .on_audio_event(AudioEvent::State(EngineState::Playing))
            .await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1"]);

        // The engine goes on to the next track by itself, without a load.
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(told(&service), ["t1", "t2"]);

        // A skip loads the one after.
        fx.send(Command::Next).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t2", "t3"]);

        // Going back to one already played is another play of it.
        fx.send(Command::JumpTo(0)).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t2", "t3", "t1"]);
    }

    #[tokio::test]
    async fn a_track_on_repeat_is_told_each_time_it_starts_over() {
        let (mut fx, service) = Fixture::signed_in().await;
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::SetRepeat(RepeatMode::One)).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1"]);
        // Handed to the engine behind itself, it starts over without a
        // load; the second time the queue is disturbed first, so it is
        // loaded afresh. Either way it is a play.
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t1"]);
        fx.send(Command::SetRepeat(RepeatMode::One)).await;
        assert_eq!(fx.engine.queued_url(), None);
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(told(&service), ["t1", "t1", "t1"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_track_skipped_past_before_it_played_is_never_told() {
        let (mut fx, service) = Fixture::signed_in().await;
        fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
        let tracks = fx.tracks[..5].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1"]);

        // Three skips, each sooner after the last than the wait before a
        // stream is asked for: t2 and t3 are never loaded.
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
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t4"));
        assert_eq!(told(&service), ["t1", "t4"]);

        // A track that is loaded but stopped before the engine plays it
        // was not played either.
        fx.app.set_delays(Duration::ZERO, Duration::ZERO);
        fx.app
            .dispatch(Command::Next)
            .await
            .expect("command succeeds");
        fx.app
            .dispatch(Command::Stop)
            .await
            .expect("command succeeds");
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(told(&service), ["t1", "t4"]);
        // However long it is left.
        tokio::time::sleep(Duration::from_secs(600)).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t4"]);
    }

    #[tokio::test]
    async fn a_track_loaded_paused_is_told_when_it_plays() {
        let (mut fx, service) = Fixture::signed_in().await;
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::Pause).await;
        // Taking the paused track out loads the next, still paused.
        fx.send(Command::RemoveFromQueue(0)).await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
        assert_eq!(told(&service), ["t1"]);
        fx.send(Command::Play).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t2"]);
    }

    #[tokio::test]
    async fn nothing_is_told_with_the_setting_off_or_nobody_signed_in() {
        let (mut fx, service) = Fixture::signed_in().await;
        let fake = service.id().clone();
        let mut events = fx.app.subscribe();
        fx.send(Command::SetReportPlays(false)).await;
        assert_eq!(events.try_recv().ok(), Some(Event::SettingsChanged));
        assert!(!fx.app.settings().playback.report_plays);
        // Saying the same again changes nothing and says nothing.
        fx.send(Command::SetReportPlays(false)).await;
        assert!(events.try_recv().is_err());

        let tracks = fx.tracks[..4].to_vec();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.settle().await;
        fx.send(Command::Next).await;
        fx.settle().await;
        assert!(told(&service).is_empty());

        // Switched on while a track plays, it holds from the next track:
        // this one started while the user wanted nothing told.
        fx.send(Command::SetReportPlays(true)).await;
        fx.send(Command::Pause).await;
        fx.send(Command::Play).await;
        fx.settle().await;
        assert!(told(&service).is_empty());
        fx.send(Command::Next).await;
        fx.settle().await;
        assert_eq!(told(&service), ["t3"]);

        // Signed out, there is nobody whose history it would be.
        fx.send(Command::SignOut(fake)).await;
        fx.send(Command::Next).await;
        fx.settle().await;
        assert_eq!(fx.playing().as_deref(), Some("t4"));
        assert_eq!(told(&service), ["t3"]);
    }

    /// The fake catalogue behind a service that takes no word of what was
    /// played, or fails when given one.
    struct Deaf {
        inner: FakeProvider,
        /// Whether it says it takes word of what was played.
        advertises: bool,
        /// How often it was told all the same.
        told: Arc<Mutex<u32>>,
    }

    #[async_trait::async_trait]
    impl Provider for Deaf {
        fn id(&self) -> &ProviderId {
            self.inner.id()
        }

        fn display_name(&self) -> &str {
            "Deaf"
        }

        fn capabilities(&self) -> azmusic_provider::Capabilities {
            self.inner
                .capabilities()
                .iter()
                .filter(|capability| self.advertises || *capability != Capability::PlayReporting)
                .collect()
        }

        async fn auth_state(&self) -> AuthState {
            self.inner.auth_state().await
        }

        async fn playback(
            &self,
            track: &TrackId,
            options: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            self.inner.playback(track, options).await
        }

        async fn report_played(&self, _: &TrackId) -> azmusic_provider::Result<()> {
            *self.told.lock().expect("not poisoned") += 1;
            Err(ProviderError::Network("no connection".into()))
        }
    }

    #[tokio::test]
    async fn a_service_that_cannot_be_told_changes_nothing_about_playback() {
        for advertises in [true, false] {
            let inner = FakeProvider::new();
            inner
                .sign_in(FakeProvider::credentials())
                .await
                .expect("signs in");
            let tracks = inner.tracks()[..2].to_vec();
            let told = Arc::<Mutex<u32>>::default();
            let provider = Deaf {
                inner,
                advertises,
                told: told.clone(),
            };
            let engine = Arc::new(NullEngine::new());
            let mut audio = engine.subscribe();
            let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
            app.set_delays(Duration::ZERO, Duration::ZERO);
            app.refresh_accounts().await;
            let mut events = app.subscribe();
            app.dispatch(Command::PlayTracks { tracks, start: 0 })
                .await
                .expect("command succeeds");
            while let Ok(event) = audio.try_recv() {
                app.on_audio_event(event).await;
            }
            for _ in 0..8 {
                tokio::task::yield_now().await;
            }
            // Asked only if it says it can be, and its failure is nobody's
            // business but the log's.
            assert_eq!(*told.lock().expect("not poisoned"), u32::from(advertises));
            assert_eq!(app.snapshot().status, PlayerStatus::Playing);
            while let Ok(event) = events.try_recv() {
                assert!(!matches!(event, Event::Error(_)), "{event:?}");
            }
        }
    }

    #[tokio::test]
    async fn a_stream_looked_for_again_is_the_same_play() {
        let (mut fx, service) = Fixture::signed_in().await;
        let tracks = vec![fx.tracks[0].clone()];
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::SetRepeat(RepeatMode::One)).await;
        fx.settle().await;
        // The second time round uses the stream found the first time.
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(told(&service), ["t1", "t1"]);
        // It stops working just after the engine said it was playing, and
        // is looked for afresh: still the second play, not a third.
        let refused = AudioEvent::Failed(AudioError::Stream("refused".into()));
        fx.app.on_audio_event(refused).await;
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(told(&service), ["t1", "t1"]);
    }

    #[tokio::test]
    async fn a_dislike_takes_the_place_of_a_like_and_can_be_taken_back() {
        let (mut fx, service) = Fixture::signed_in().await;
        let fake = service.id().clone();
        let tracks = fx.tracks[..2].to_vec();
        let first = tracks[0].id.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::Rate {
            track: first.clone(),
            status: LikeStatus::Liked,
        })
        .await;
        let mut events = fx.app.subscribe();

        fx.send(Command::Rate {
            track: first.clone(),
            status: LikeStatus::Disliked,
        })
        .await;
        assert_eq!(
            fx.app.snapshot().track.map(|track| track.like),
            Some(LikeStatus::Disliked)
        );
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(heard.iter().any(|event| matches!(event, Event::Player(_))));
        assert!(heard.contains(&Event::Rated {
            track: first.clone(),
            status: LikeStatus::Disliked
        }));
        // No longer liked, at the service too.
        let liked = fx.app.library(&fake, LibrarySection::Liked).await.unwrap();
        assert!(liked.is_empty());

        fx.send(Command::Rate {
            track: first.clone(),
            status: LikeStatus::Indifferent,
        })
        .await;
        assert_eq!(fx.app.queue()[0].like, LikeStatus::Indifferent);

        // A dislike the service refuses is told, and nothing changes.
        fx.send(Command::SignOut(fake)).await;
        let mut events = fx.app.subscribe();
        let refused = fx
            .app
            .dispatch(Command::Rate {
                track: first,
                status: LikeStatus::Disliked,
            })
            .await;
        assert!(refused.is_err());
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::Error("sign in to use this".into()))
        );
        assert!(events.try_recv().is_err());
        assert_eq!(fx.app.queue()[0].like, LikeStatus::Indifferent);
    }

    #[tokio::test]
    async fn playlists_are_made_renamed_and_deleted_and_each_is_announced() {
        let (mut fx, service) = Fixture::signed_in().await;
        let fake = service.id().clone();
        let track = fx.tracks[0].id.clone();
        let mut events = fx.app.subscribe();

        fx.send(Command::CreatePlaylist {
            provider: fake.clone(),
            title: "  Evening ".into(),
            description: " Slow ones.  ".into(),
            privacy: PlaylistPrivacy::Private,
            tracks: vec![track],
        })
        .await;
        let Some(Event::PlaylistCreated(made)) = events.try_recv().ok() else {
            panic!("the new playlist is announced");
        };
        assert_eq!(made.title, "Evening");
        assert!(made.editable);
        assert_eq!(made.track_count, Some(1));
        assert_eq!(
            service.playlist_details(&made.id),
            Some(("Slow ones.".to_owned(), PlaylistPrivacy::Private))
        );
        assert_eq!(fx.app.playlist(&made.id).await.unwrap().1.len(), 1);

        fx.send(Command::EditPlaylist {
            playlist: made.id.clone(),
            title: Some(" Late evening ".into()),
            description: None,
        })
        .await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::PlaylistEdited {
                playlist: made.id.clone(),
                title: Some("Late evening".into()),
                description: None,
            })
        );
        assert_eq!(
            fx.app.playlist(&made.id).await.unwrap().0.title,
            "Late evening"
        );
        // Only the description: the title stays.
        fx.send(Command::EditPlaylist {
            playlist: made.id.clone(),
            title: None,
            description: Some(String::new()),
        })
        .await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::PlaylistEdited {
                playlist: made.id.clone(),
                title: None,
                description: Some(String::new()),
            })
        );
        assert_eq!(
            service.playlist_details(&made.id),
            Some((String::new(), PlaylistPrivacy::Private))
        );
        // Nothing to change asks nothing and says nothing.
        fx.send(Command::EditPlaylist {
            playlist: made.id.clone(),
            title: None,
            description: None,
        })
        .await;
        assert!(events.try_recv().is_err());

        fx.send(Command::DeletePlaylist(made.id.clone())).await;
        assert_eq!(
            events.try_recv().ok(),
            Some(Event::PlaylistDeleted(made.id.clone()))
        );
        assert!(fx.app.playlist(&made.id).await.is_err());

        // What the service refuses is told in the window, and nothing is
        // announced: a title of spaces, and a playlist that is not the
        // user's own.
        let nameless = Command::CreatePlaylist {
            provider: fake.clone(),
            title: "   ".into(),
            description: String::new(),
            privacy: PlaylistPrivacy::Private,
            tracks: Vec::new(),
        };
        let theirs: PlaylistId = "fake:pl1".parse().unwrap();
        let unnamed = Command::EditPlaylist {
            playlist: theirs.clone(),
            title: Some("Mine now".into()),
            description: None,
        };
        for refused in [nameless, unnamed, Command::DeletePlaylist(theirs)] {
            assert!(fx.app.dispatch(refused).await.is_err());
            assert!(matches!(events.try_recv().ok(), Some(Event::Error(_))));
            assert!(events.try_recv().is_err());
        }
        assert!(matches!(
            fx.app
                .dispatch(Command::CreatePlaylist {
                    provider: ProviderId::new("nobody").unwrap(),
                    title: "Evening".into(),
                    description: String::new(),
                    privacy: PlaylistPrivacy::Private,
                    tracks: Vec::new(),
                })
                .await,
            Err(CoreError::UnknownProvider(_))
        ));
    }
}
