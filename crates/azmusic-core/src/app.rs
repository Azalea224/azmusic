// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The App API: queries, commands and events.

mod listener;
mod listening;
mod saving;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_audio::{AudioEngine, AudioError, AudioEvent, EngineState};
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, CategoryId, Comments, Episode, Item, LikeStatus, Page,
    Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchQuery, SearchResults,
    SearchSuggestion, Track, TrackId,
};
use azmusic_provider::{
    Account, AudioQuality, AuthState, Browser, Capability, Credentials, Imported, LibraryPart,
    LibrarySection, LinkSignIn, LinkTarget, NewPlaylist, Playback, PlayerSession, PlaylistPrivacy,
    Provider, ProviderError, Requirement, ResolveOptions, SessionCommand, SessionEvent,
    SignInChoice, SignInMethod, StreamDescriptor,
};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinSet;

use crate::activation::ActivationToken;
use crate::add_ons::{AddOn, KNOWN};
use crate::extras::{
    DiscordState, PluginInfo, PluginSlot, PluginWidget, Source, SourceApplication, SourceNotice,
    UpdateState,
};
use crate::offline::SaveState;
use crate::offline::names::digest;
use crate::offline::source::{OfflineSource, off_the_workers};
use crate::offline::store::{OpenError, Store};
use crate::settings::{Appearance, Discord, General, SPEED_RANGE, is_application_id};
use crate::streams::{Kept, Streams};
use crate::{Queue, RepeatMode, Settings};

use listener::Events;
pub use listener::{Heard, Listener};

/// How long to wait for a service to say what to play after a track.
const RADIO_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a provider's own player is given to stop before azmusic goes
/// on without it.
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// Why the core could not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// No provider with this id is registered.
    #[error("unknown provider {0}")]
    UnknownProvider(ProviderId),
    /// The source has something the user is to agree to before it is
    /// switched on ([`Provider::notice`]), and they have not. Holds its
    /// name.
    #[error(
        "{0} stays off until you have read what it says about itself and agreed to it: switch it on in the settings."
    )]
    NotAgreed(String),
    /// The provider reported a failure.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// The audio engine reported a failure.
    #[error(transparent)]
    Audio(#[from] AudioError),
    /// The provider answered with a player of its own without having said
    /// that it plays in one ([`Capability::OwnPlayer`]).
    #[error("{0} gave a player of its own where a stream was asked for")]
    UnexpectedPlayer(ProviderId),
    /// A link that no provider recognises.
    #[error("this link is not one azmusic can open")]
    UnknownLink,
    /// This run has no folder to keep saved songs and offline playlists
    /// in: it was given none, or another azmusic has it open.
    #[error(
        "Songs cannot be kept for offline in this azmusic: it has no folder of its own for them."
    )]
    NoOfflineLibrary,
    /// Something was asked of a source that is switched off and that
    /// only a source that is on is asked: to look for what there is to
    /// sign in to, which may search the network. Holds its name.
    #[error("{0} is switched off: switch it on in the settings first.")]
    SourceOff(String),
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
    /// Finding or buffering the stream, to play it.
    Loading,
    /// Playing.
    Playing,
    /// Paused. Also said of a track that is still being found or
    /// buffered and will wait, paused, once it is there.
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
    /// Playback speed, 1.0 is normal: how fast the current track plays,
    /// which is not always what the user set (see `own_player`).
    pub speed: f32,
    /// Whether the current track plays in its provider's own player,
    /// which knows no speed but the normal one.
    pub own_player: bool,
    /// Whether what plays is a broadcast, as a radio station sends one
    /// ([`StreamDescriptor::live`]): it has no length, so `duration` is
    /// `None`, [`Command::Seek`] does nothing, and it plays at normal
    /// speed. `position` is how long it has been listened to.
    pub live: bool,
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
    /// one that is playing moves on to the next, or stops at the end; a
    /// queue that repeats as a whole goes on with its first.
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
    /// Switch a music source on or off. One that is off is not shown and
    /// is asked nothing; what is already in the queue from it still
    /// plays. The last source that is on stays on. Listeners hear
    /// [`Event::SettingsChanged`], and [`Event::SourceChanged`] if the
    /// window's source was the one switched off. One with a notice the
    /// user has not agreed to is not switched on, which is told in words:
    /// see [`Command::AgreeToSource`].
    ///
    /// The command is done when the source is on or off. One switched on
    /// is then asked who is signed in, and what the sources need is
    /// looked at again: [`Event::AccountChanged`] and
    /// [`Event::RequirementsChanged`] tell of the answers.
    SetSourceEnabled {
        /// The provider.
        provider: ProviderId,
        /// On or off.
        on: bool,
    },
    /// The user has read what a source says about itself
    /// ([`Source::notice`]) and agrees to it: it is remembered and the
    /// source is switched on, as by [`Command::SetSourceEnabled`]. Taken
    /// only for the words the source has now; any others change nothing,
    /// which is told in words. Switching the source off later does not
    /// take the agreement back.
    AgreeToSource {
        /// The provider.
        provider: ProviderId,
        /// The words the user was shown, unchanged.
        notice: String,
    },
    /// Show another source in the window: its home, search and library.
    /// It has to be switched on. Listeners hear
    /// [`Event::SourceChanged`].
    SetCurrentSource(ProviderId),
    /// Change the folders a source plays from, for one that plays from
    /// folders ([`Provider::plays_folders`]). The core only keeps them;
    /// whoever built that provider hears [`Event::SettingsChanged`] and
    /// tells it.
    SetSourceFolders {
        /// The provider.
        provider: ProviderId,
        /// The folders, as the user chose them.
        folders: Vec<String>,
    },
    /// Name the application a source asks its service in the name of, for
    /// one that wants an application registered
    /// ([`Provider::application`]); empty goes back to the one that came
    /// with azmusic, or to none. The core only keeps it; whoever built
    /// that provider hears [`Event::SettingsChanged`] and tells it.
    /// Something that cannot be such an id is refused in words.
    SetSourceApplication {
        /// The provider.
        provider: ProviderId,
        /// The application's id.
        id: String,
    },
    /// Say how a source stands, in a sentence the settings show under
    /// its name; empty takes it away. For whoever looks after a provider
    /// that works by itself, as the one that reads folders does.
    /// Listeners hear [`Event::SourceNoteChanged`].
    SetSourceNote {
        /// The provider.
        provider: ProviderId,
        /// The sentence.
        note: String,
    },
    /// Say that what a source holds has changed by itself, as when a
    /// look through folders is done. Listeners hear
    /// [`Event::SourceRefreshed`] and show its pages afresh.
    NoteSourceRefreshed(ProviderId),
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
    /// Save tracks to play with no network: each is fetched into
    /// azmusic's own folder, one at a time, and from then on plays from
    /// its file. A track that is saved or waits already is passed over;
    /// one that failed before is tried again. Listeners hear
    /// [`Event::SaveChanged`] as each track's state changes and
    /// [`Event::SavesChanged`] as the queue does. A source that has
    /// something to say first ([`App::save_notice`]) holds its tracks
    /// back until [`Command::AnswerSaveNotice`].
    SaveTracks(Vec<Track>),
    /// Forget that tracks were saved and remove their files. One that
    /// waits to be saved no longer does, one being saved is given up,
    /// and one that failed is no longer listed as failed. An offline
    /// playlist that lists the track keeps it; it plays from its service
    /// again.
    RemoveSaved(Vec<TrackId>),
    /// Drop every track that waits to be saved and give up the one
    /// being saved. What is saved stays.
    CancelSaves,
    /// Make a playlist that is kept on this computer alone, of tracks of
    /// any source. Each track whose source can save, and that is not
    /// saved yet, is saved as for [`Command::SaveTracks`]. Listeners
    /// hear [`Event::PlaylistCreated`].
    CreateOfflinePlaylist {
        /// Its title.
        title: String,
        /// The tracks it starts with, in order. May be none.
        tracks: Vec<Track>,
    },
    /// Add tracks of any source to the end of an offline playlist, but
    /// for the ones it lists already, and save them as for
    /// [`Command::CreateOfflinePlaylist`]. Listeners hear
    /// [`Event::PlaylistChanged`].
    AddToOfflinePlaylist {
        /// The playlist: one of [`App::offline_playlists`].
        playlist: PlaylistId,
        /// What to add, in order.
        tracks: Vec<Track>,
    },
    /// Save at another quality from the next track on. What is saved
    /// stays as it is.
    SetOfflineQuality(AudioQuality),
    /// Answer what a source says before it saves for the first time
    /// ([`App::save_notice`]). Agreeing is kept in the settings and lets
    /// its tracks be saved, now and from then on; not agreeing drops the
    /// tracks of it that wait, which stay in any offline playlist they
    /// were added to.
    AnswerSaveNotice {
        /// The source the notice is of.
        provider: ProviderId,
        /// Whether the user agreed.
        agreed: bool,
    },
    /// Follow a podcast, or stop following it, at a source that keeps
    /// such a list ([`Capability::Subscriptions`]). Listeners hear
    /// [`Event::SubscriptionChanged`]; a failure is sent as
    /// [`Event::Error`].
    SetSubscribed {
        /// The podcast.
        podcast: PodcastId,
        /// Whether it is to be followed.
        on: bool,
    },
    /// Follow the shows in a list another podcast program wrote (an OPML
    /// file), at a source that takes one
    /// ([`Capability::SubscriptionImport`]). The core reads the file, as
    /// far as a list can be long, and hands the source what is in it.
    /// Listeners hear [`Event::SubscriptionsImported`]; a file that
    /// cannot be read or is no such list is sent as [`Event::Error`].
    ImportSubscriptions {
        /// The source to follow them at.
        provider: ProviderId,
        /// The file the user picked.
        file: PathBuf,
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
    /// The window is to show another music source: [`App::source`].
    SourceChanged,
    /// What is said about a source changed: [`App::sources`].
    SourceNoteChanged,
    /// What a source holds changed by itself. A page of it that was
    /// fetched before this is out of date.
    SourceRefreshed(ProviderId),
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
    /// How tracks stand with being saved for offline changed. Carries how
    /// they stand now. What changes for many at once, as when a playlist
    /// is saved, is one event.
    SaveChanged {
        /// The tracks.
        tracks: Arc<[TrackId]>,
        /// Their state now.
        state: SaveState,
    },
    /// The queue of saves changed: what waits, what is being saved, how
    /// many are done or which failed. Read it with [`App::saves`].
    SavesChanged,
    /// What [`App::save_notice`] answers changed: a source has something
    /// to say before its tracks are saved, or no longer has.
    SaveNoticeChanged,
    /// A podcast is followed now, or no longer is. Sent after its source
    /// took the change.
    SubscriptionChanged {
        /// The podcast.
        podcast: PodcastId,
        /// Whether it is followed now.
        on: bool,
    },
    /// The shows of a list were followed at a source: what the source
    /// lists as followed is out of date. Carries how it went, to tell
    /// the user.
    SubscriptionsImported {
        /// The source.
        provider: ProviderId,
        /// How many shows were added, and how many were not.
        imported: Imported,
    },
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
        /// Move on to the next track when more arrive, provided nothing
        /// has been loaded or stopped since that was wanted: the load it
        /// was wanted under ([`State::load_generation`]) is still the
        /// last. The current track may be another row by then.
        advance: Option<u64>,
        /// Playback ran out while waiting, and "loading" is being shown
        /// under this load generation ([`State::load_generation`]).
        waiting: Option<u64>,
    },
}

/// How often a source that names nobody is asked once more who is signed
/// in before it is believed ([`App::heard`]). More than once, since a
/// network that has just come back may well go again.
const MORE_LOOKS: u8 = 3;

/// What to do once more tracks have arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Only add them.
    Nothing,
    /// Move on to the first of them; the current track is still playing.
    Advance,
    /// Move on to the first of them; nothing is playing meanwhile. Only
    /// if the load that ended ([`State::load_generation`]) is still the
    /// last: what was chosen since is not to be waited past.
    AdvanceAndWait(u64),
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

/// The provider's own player, while it plays the current track in place of
/// the engine.
struct OwnPlayer {
    /// The load it was begun for ([`State::load_generation`]). What it
    /// says is dropped once this is no longer the session in use.
    generation: u64,
    session: Arc<dyn PlayerSession>,
    /// Dropped with this, which is how the task that listens to the
    /// player learns that it is over.
    _listening: watch::Sender<()>,
}

impl std::fmt::Debug for OwnPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnPlayer")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// What a track is played with.
enum Found {
    /// A stream for the engine, and whether it was found earlier rather
    /// than just now.
    Stream(StreamDescriptor, bool),
    /// The provider's own player.
    Session(Arc<dyn PlayerSession>),
}

/// A load that has begun: the track is shown as the one loading and the
/// one before it is let go of. Finding its stream, which may take as long
/// as a service takes to answer, is still to do ([`App::finish_load`]).
struct Begun {
    track: Track,
    /// Which load it is ([`State::load_generation`]).
    generation: u64,
    /// The provider's own player the track before played in, still to be
    /// told to stop.
    own_player: Option<Arc<dyn PlayerSession>>,
    /// Whether the engine is still to be stopped, the track before having
    /// played to its end ([`App::track_ended`]).
    to_silence: bool,
}

/// Lets go of a provider's own player: tells it to stop, which is the last
/// it hears of the track. Waited for, within reason, so that a stop never
/// overtakes the start of the track that comes after.
async fn let_go(session: Option<Arc<dyn PlayerSession>>) {
    let Some(session) = session else {
        return;
    };
    match tokio::time::timeout(STOP_TIMEOUT, session.command(SessionCommand::Stop)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(%error, "the provider's player did not stop"),
        Err(_) => tracing::debug!("the provider's player took too long to stop"),
    }
}

impl State {
    /// Takes the provider's own player out of use, if one is in use. What
    /// it says from here on is not listened to; it still has to be told
    /// to stop ([`let_go`]).
    fn own_player_over(&mut self) -> Option<Arc<dyn PlayerSession>> {
        // Whatever the track was played in, playback is leaving it.
        self.leave();
        self.own_player.take().map(|own| own.session)
    }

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

    /// Makes `requirements` what the sources have answered, in the order
    /// they are listed in, and says whether that is news. While a first
    /// look is not `finished`, that nothing is needed so far is not taken
    /// for an answer: the sources still to be heard may need something.
    fn gather_needs(&mut self, listed: &[ProviderId], finished: bool) -> bool {
        let found: Vec<Requirement> = listed
            .iter()
            .filter_map(|id| self.needs.get(id))
            .flatten()
            .cloned()
            .collect();
        let says_something = finished || self.requirements.is_some() || !found.is_empty();
        if !says_something || self.requirements.as_ref() == Some(&found) {
            return false;
        }
        self.requirements = Some(found);
        true
    }

    /// Notes that who is signed in to a source was asked or told just
    /// now, which makes every answer still on its way an old one.
    fn account_turn(&mut self, provider: &ProviderId) -> u64 {
        let turn = self.account_turns.entry(provider.clone()).or_default();
        *turn += 1;
        *turn
    }

    /// Whether somebody is signed in to a source, as last heard.
    fn somebody_in(&self, provider: &ProviderId) -> bool {
        matches!(self.accounts.get(provider), Some(AuthState::SignedIn(_)))
    }

    /// Notes that the next answers of a source are each a reason to ask it
    /// who is signed in, `looks` of them, or as many as were left if that
    /// is more. With none left it is believed.
    fn ask_again(&mut self, provider: &ProviderId, looks: u8) {
        if looks > 0 {
            let left = self.ask_again.entry(provider.clone()).or_default();
            *left = looks.max(*left);
        }
    }

    /// Notes that the engine is being stopped, or has stopped by itself:
    /// it has nothing loaded and nothing queued.
    fn engine_unloaded(&mut self) {
        // Playback is leaving the track that was loaded, if it has not
        // been said to have ended.
        self.leave();
        self.queued_next = None;
        self.taken_back = None;
        self.unloaded = true;
        self.unheard = false;
        self.buffering = false;
        self.live = false;
    }

    /// Whether what the engine says of a stream having ended or failed,
    /// or of its length, is about one the core has let go of since: it
    /// has stopped the engine, or handed it another stream that the engine
    /// has yet to say a word of. Its events arrive a moment after the fact.
    fn engine_is_behind(&self) -> bool {
        self.unloaded || self.unheard
    }

    /// Begins loading the track under the cursor, if there is one: from
    /// here on it is the one shown, as loading, and whatever is still on
    /// its way for the load before is dropped. The engine has yet to be
    /// stopped and the track's stream to be found: [`App::load_begun`] and
    /// [`App::finish_load`].
    ///
    /// Done in the same breath as whatever moved the cursor, with the
    /// state held from the one to the other ([`App::move_and_begin`]).
    /// Let go of in between, the queue has moved while the load is still
    /// numbered as the track before's: the end of that track, heard of
    /// just then, counts and moves the cursor a second time.
    ///
    /// With `play` the track plays once it is there, and without it
    /// waits paused; a Play or a Pause made while it is found changes
    /// which ([`State::to_play`]).
    ///
    /// Nothing is begun once azmusic is closing ([`State::closing`]).
    fn begin_load(&mut self, play: bool) -> Option<Begun> {
        if self.closing {
            return None;
        }
        let track = self.queue.current().cloned()?;
        // While the position is still that of the track before.
        self.leave();
        self.load_generation += 1;
        self.to_play = play;
        self.status = self.waiting_status();
        self.position = Duration::ZERO;
        self.duration = track.duration;
        // The engine is stopped next, which drops what it had queued.
        self.engine_unloaded();
        self.loaded = Some((self.load_generation, track.id.clone()));
        self.finding = Some(self.load_generation);
        Some(Begun {
            track,
            generation: self.load_generation,
            own_player: self.own_player_over(),
            to_silence: false,
        })
    }

    /// Whether the current track is still to come: its stream or its
    /// provider's player is being found, or playback ran out and waits
    /// for more tracks. Nothing is loaded then for a Play or a Pause to
    /// reach, and what the engine says is of a stream from before.
    fn awaiting(&self) -> bool {
        let waits_for_more = matches!(
            self.extension,
            Extension::Fetching { waiting: Some(waiting), .. } if waiting == self.load_generation
        );
        self.finding == Some(self.load_generation) || waits_for_more
    }

    /// What is shown while a track is on its way, or buffers: loading if
    /// it is to play, and paused if it is to wait. A client with no word
    /// for loading, as MPRIS has none, takes loading for playing.
    fn waiting_status(&self) -> PlayerStatus {
        if self.to_play {
            PlayerStatus::Loading
        } else {
            PlayerStatus::Paused
        }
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
    /// What each source last answered to that, which `requirements` is
    /// put together from. A source that is asked again keeps its last
    /// answer until it has given the new one.
    needs: HashMap<ProviderId, Vec<Requirement>>,
    /// Counts the looks at what the providers need. A look takes a
    /// moment, and the answer of one begun before another is dropped.
    requirements_asked: u64,
    /// How showing the song on Discord stands, as the presence task last
    /// told.
    discord: DiscordState,
    /// Who is signed in to each provider, as last heard.
    accounts: HashMap<ProviderId, AuthState>,
    /// Counts, for each provider, the times that was asked, heard or made
    /// moot by switching the source off. An answer takes a moment, and
    /// one from before the last of those is dropped.
    account_turns: HashMap<ProviderId, u64>,
    /// The providers with nobody signed in as far as they last said, and
    /// a reason to ask again: the next answer one of them gives has it
    /// asked who is signed in, and how many times that may still happen.
    /// See [`App::heard`].
    ask_again: HashMap<ProviderId, u8>,
    /// What is said about each source: [`Command::SetSourceNote`].
    source_notes: HashMap<ProviderId, String>,
    /// Counts how often the whole queue was replaced or emptied, so tracks
    /// fetched for one queue are not added to another.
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
    /// Whether the engine has been handed a stream and has not yet said
    /// what it is doing with it. An engine says that it is buffering,
    /// playing or paused before it says that a stream has ended or
    /// failed, so until then an end or a failure is the stream before's.
    unheard: bool,
    /// Whether the engine has a stream and is buffering, by its last word
    /// or for want of a first. It may then say nothing of a Play or a
    /// Pause: mpv 0.37 does not, paused as it goes straight on to a song
    /// of another format, until it plays on.
    buffering: bool,
    /// Whether the stream the engine has is a broadcast
    /// ([`StreamDescriptor::live`]): it has no length and nowhere to seek
    /// to, nothing is found or queued to follow it, and its end is the
    /// station having stopped, not a track having played.
    live: bool,
    /// Whether the engine was told to play at normal speed for a
    /// broadcast, whatever speed is set. Put right at the next stream
    /// that is none.
    at_normal_speed: bool,
    /// The waits before a stream is asked for: [`LOAD_DELAY`] and
    /// [`AHEAD_DELAY`], apart from in tests.
    load_delay: Duration,
    ahead_delay: Duration,
    /// The load ([`State::load_generation`]) whose track was last seen to
    /// start playing. A track counts as played once for each load that
    /// gets as far as playing, which is what the service is told.
    play_noted: Option<u64>,
    /// The track [`State::begin_load`] last began to load, and the load
    /// it was. The engine moving on by itself is a load with no entry
    /// here: the queue moves in the same breath, so its current track is
    /// the one.
    loaded: Option<(u64, TrackId)>,
    /// The provider's own player, while the current track plays in one.
    /// The engine is unloaded meanwhile, and what it says is not about
    /// this track.
    own_player: Option<OwnPlayer>,
    /// Whether what is loaded, or on its way, is to play rather than to
    /// wait paused: what the last load, Play or Pause said. A track that
    /// is still being found has nothing loaded to tell, so this is what
    /// it is handed over with when it is there. Only the core's own
    /// commands change it, never what a player reports: a provider's
    /// player that said "paused" before it was told to play would
    /// otherwise never be told.
    to_play: bool,
    /// The load ([`State::load_generation`]) whose stream, or whose
    /// provider's player, is still being found. `None` once it was
    /// handed over or could not be found.
    finding: Option<u64>,
    /// The tracks that wait to be saved for offline, and how the saving
    /// goes.
    saves: saving::SaveQueue,
    /// Whether azmusic is closing: [`App::shut_down`] was called. From
    /// then on nothing is begun that asks a source for a stream or for
    /// what to play, starts its player or tells it of a play, whatever
    /// the engine says and whatever command comes: the sources' programs
    /// are ended next, and one asked after that would start again with
    /// nobody left to end it.
    closing: bool,
    /// The track that is loaded, while its source keeps how far the
    /// listener got in it ([`Capability::Positions`]). `None` for every
    /// other track. Whatever makes another load the last, or lets go of
    /// what plays, takes it in the same breath ([`State::leave`]).
    listening: Option<listening::Listening>,
    /// The load ([`State::load_generation`]) in which the user last
    /// picked a place by themself. A place its source names after that
    /// is not gone to.
    chose_a_place: Option<u64>,
    /// The line to the task that tells sources of places. `None` until
    /// a track was loaded whose source keeps them.
    places: Option<listening::Places>,
}

/// The application core. Cheap to clone; all clones share one state.
#[derive(Clone)]
pub struct App {
    providers: Arc<BTreeMap<ProviderId, Arc<dyn Provider>>>,
    /// The providers' ids in the order they were handed over, which is
    /// the order they are listed in.
    listed: Arc<Vec<ProviderId>>,
    engine: Arc<dyn AudioEngine>,
    state: Arc<Mutex<State>>,
    /// Held by whoever hands the engine a stream, or stops it for a load
    /// or a stop: one at a time, since the engine may take a second over
    /// a load and the state is not held that long. Taken before the
    /// state, never while the state is held.
    engine_turn: Arc<Mutex<()>>,
    events: Events,
    /// What was reported before anyone was there to show it: see
    /// [`App::subscribe_from_the_start`]. `None` once that was called.
    early_errors: Arc<Mutex<Option<Vec<String>>>>,
    /// The page last asked for before anyone was there to open it: see
    /// [`App::listen_for_pages`].
    early_page: Arc<Mutex<EarlyPage>>,
    /// The saved songs and the offline playlists. `None` in a run that
    /// has no folder for them: [`App::new`].
    offline: Option<Arc<Store>>,
    /// A lock of its own, taken for a moment and with nothing else locked
    /// inside it.
    notices: Arc<Mutex<NoticeDigests>>,
}

/// What the settings keep of a notice the user agreed to: a digest of its
/// words. Which sources are on is asked all the time and depends on it, so
/// the last one of each source is kept, with the words it is of: a source
/// may change them while azmusic runs.
#[derive(Default)]
struct NoticeDigests {
    kept: HashMap<ProviderId, (String, String)>,
    /// How many were worked out.
    #[cfg(test)]
    made: usize,
}

impl NoticeDigests {
    fn of(&mut self, provider: &ProviderId, words: String) -> &str {
        let stale = self
            .kept
            .get(provider)
            .is_none_or(|(known, _)| *known != words);
        if stale {
            #[cfg(test)]
            {
                self.made += 1;
            }
            let made = digest("source notice", &words);
            self.kept.insert(provider.clone(), (words, made));
        }
        self.kept.get(provider).map_or("", |(_, digest)| digest)
    }
}

/// Waits until every source has been heard. One that fails is passed over.
async fn all_heard(mut asked: JoinSet<()>) {
    while let Some(done) = asked.join_next().await {
        if done.is_err() {
            tracing::warn!("a music source failed at a question and gave no answer");
        }
    }
}

/// How many failures are kept for the window to show when it opens. The
/// first few are the ones that say what went wrong.
const EARLY_ERRORS: usize = 8;

/// What became of the pages asked for before the window listened.
#[derive(Debug, Default)]
enum EarlyPage {
    /// Nobody asked for one yet.
    #[default]
    None,
    /// The last one asked for.
    Kept(PageRef),
    /// The window listens, and hears of each as it is asked for.
    Heard,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("providers", &self.providers.keys())
            .finish_non_exhaustive()
    }
}

impl App {
    /// Builds the core around a set of providers and an audio engine,
    /// with no folder to keep saved songs in: nothing is saved, there
    /// are no offline playlists, and the commands about them fail in
    /// words. [`App::with_offline`] is the one with such a folder.
    pub fn new(
        providers: impl IntoIterator<Item = Arc<dyn Provider>>,
        engine: Arc<dyn AudioEngine>,
    ) -> Self {
        let mut listed = Vec::new();
        let providers: BTreeMap<ProviderId, Arc<dyn Provider>> = providers
            .into_iter()
            .map(|p| {
                if !listed.contains(p.id()) {
                    listed.push(p.id().clone());
                }
                (p.id().clone(), p)
            })
            .collect();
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
            needs: HashMap::new(),
            requirements_asked: 0,
            discord: DiscordState::default(),
            accounts: HashMap::new(),
            account_turns: HashMap::new(),
            ask_again: HashMap::new(),
            source_notes: HashMap::new(),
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
            unheard: false,
            buffering: false,
            live: false,
            at_normal_speed: false,
            load_delay: LOAD_DELAY,
            ahead_delay: AHEAD_DELAY,
            play_noted: None,
            loaded: None,
            own_player: None,
            to_play: false,
            finding: None,
            saves: saving::SaveQueue::default(),
            closing: false,
            listening: None,
            chose_a_place: None,
            places: None,
        };
        Self {
            providers: Arc::new(providers),
            listed: Arc::new(listed),
            engine,
            state: Arc::new(Mutex::new(state)),
            engine_turn: Arc::default(),
            events: Events::new(256),
            early_errors: Arc::new(Mutex::new(Some(Vec::new()))),
            early_page: Arc::default(),
            offline: None,
            notices: Arc::default(),
        }
    }

    /// Builds the core as [`App::new`] does, with `folder` to keep saved
    /// songs and offline playlists in. What it holds is one more music
    /// source, listed last: [`OFFLINE_SOURCE`](crate::OFFLINE_SOURCE).
    ///
    /// The folder is read here, before anything else starts. If it
    /// cannot be used the core is built without it, as by [`App::new`],
    /// and says why to the window unless the reason is that another
    /// azmusic has the folder open, which is how an extra instance is
    /// meant to run.
    pub fn with_offline(
        providers: impl IntoIterator<Item = Arc<dyn Provider>>,
        engine: Arc<dyn AudioEngine>,
        folder: impl AsRef<Path>,
    ) -> Self {
        let mut providers: Vec<Arc<dyn Provider>> = providers.into_iter().collect();
        let (store, trouble) = match Store::open(folder.as_ref()) {
            Ok(opened) => {
                let trouble = opened.put_aside.map(|aside| {
                    format!(
                        "The list of saved songs could not be read, so azmusic starts with \
                         none saved. The list was kept as {}.",
                        aside.display()
                    )
                });
                (Some(Arc::new(opened.store)), trouble)
            }
            Err(OpenError::InUse) => {
                tracing::info!(
                    "another azmusic has the saved songs open; this one runs without them"
                );
                (None, None)
            }
            Err(error) => {
                tracing::warn!(%error, "running without saved songs");
                let trouble = format!("Songs cannot be saved for offline in this run: {error}.");
                (None, Some(trouble))
            }
        };
        let source = store.clone().and_then(OfflineSource::new);
        let store = store.filter(|_| source.is_some());
        providers.extend(source.map(|source| Arc::new(source) as Arc<dyn Provider>));
        let mut app = Self::new(providers, engine);
        app.offline = store;
        if let Some(trouble) = trouble {
            app.emit_error(trouble);
        }
        app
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
    /// until [`App::check_requirements`] has finished once, or a source
    /// has named something it needs.
    pub fn requirements(&self) -> Option<Vec<Requirement>> {
        self.lock().requirements.clone()
    }

    /// Asks every source that is on what it needs from the computer and
    /// keeps the answers; listeners hear [`Event::RequirementsChanged`]
    /// when they differ from the ones before. A provider answers without
    /// asking its service anything, but may run programs to find out,
    /// which takes a moment: call this at start-up from a task, as
    /// [`App::refresh_accounts`] is, so the window does not wait for it.
    ///
    /// The sources are asked at the same time and each answer counts as
    /// it comes, so a slow source holds up only its own. This is done
    /// when all have answered.
    pub async fn check_requirements(&self) {
        let look = self.begin_look();
        self.look(look).await;
    }

    /// Begins a look at what the sources need, which makes any before it
    /// an old one: its number, and the sources to ask. What a source that
    /// is off by now had answered is forgotten at once.
    fn begin_look(&self) -> (u64, Vec<ProviderId>) {
        let asked = {
            let mut state = self.lock();
            state.requirements_asked += 1;
            state.requirements_asked
        };
        // Read after the number was given out: the newest look then goes
        // by the newest settings.
        let on = self.on();
        let changed = {
            let mut state = self.lock();
            state.requirements_asked == asked && {
                state.needs.retain(|id, _| on.contains(id));
                state.gather_needs(&self.listed, false)
            }
        };
        if changed {
            self.emit(Event::RequirementsChanged);
        }
        (asked, on)
    }

    async fn look(&self, (asked, on): (u64, Vec<ProviderId>)) {
        let mut answers = JoinSet::new();
        for id in on {
            let Some(provider) = self.providers.get(&id).cloned() else {
                continue;
            };
            let app = self.clone();
            answers.spawn(async move {
                let needs = provider.requirements().await;
                app.needs_heard(asked, &id, needs);
            });
        }
        all_heard(answers).await;
        let changed = {
            let mut state = self.lock();
            state.requirements_asked == asked && state.gather_needs(&self.listed, true)
        };
        if changed {
            self.emit(Event::RequirementsChanged);
        }
    }

    /// Takes in what one source answered to a look, unless a look begun
    /// after it knows better, or soon will, or the source is off by now.
    fn needs_heard(&self, asked: u64, id: &ProviderId, needs: Vec<Requirement>) {
        if !self.on().contains(id) {
            return;
        }
        let changed = {
            let mut state = self.lock();
            if state.requirements_asked != asked || state.needs.get(id) == Some(&needs) {
                return;
            }
            state.needs.insert(id.clone(), needs.clone());
            state.gather_needs(&self.listed, false)
        };
        for requirement in &needs {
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
        if changed {
            self.emit(Event::RequirementsChanged);
        }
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
    ///
    /// The task takes each event in and waits for nothing: a track that
    /// an event has begun to load is found on a task of its own, which
    /// ends when the track is loaded or no longer wanted. Finding it can
    /// take as long as a service takes to answer, and what the engine
    /// says meanwhile, of a track chosen since, has to be heard.
    pub fn spawn_engine_listener(&self) -> tokio::task::JoinHandle<()> {
        let app = self.clone();
        let mut audio = self.engine.subscribe();
        tokio::spawn(async move {
            loop {
                match audio.recv().await {
                    Ok(event) => {
                        if let Some(begun) = app.take_in(event) {
                            let app = app.clone();
                            tokio::spawn(async move {
                                // A failure has already been reported.
                                let _ = app.finish_load(begun).await;
                            });
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "fell behind on audio events");
                        app.engine_went_unheard();
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    /// The task that listens to the engine fell behind, and the oldest of
    /// what the engine said since is gone unheard.
    ///
    /// The first word of the stream the engine was handed may be among
    /// it. Waited for all the same ([`State::unheard`]), it would never
    /// come: the stream's positions and its end would be dropped, and the
    /// queue would stop there. So it is taken as said. If it was not
    /// among what is gone it comes next, and until it has, an end of the
    /// stream before that is still to be heard counts as this one's and
    /// a track is passed over. That takes a track that ended just as
    /// another was chosen, on top of falling this far behind; a queue
    /// that stops takes only the second.
    ///
    /// Nothing else is mended, since an engine cannot be asked where it
    /// stands. What is shown stays as last heard until the engine next
    /// says what it is doing: a stream whose first word is gone shows as
    /// loading, with no position, until then. And an end, a failure or a
    /// move to the next stream that went unheard is not made up for.
    fn engine_went_unheard(&self) {
        self.lock().unheard = false;
    }

    /// The ids and display names of the registered providers, in the
    /// order they were handed over.
    pub fn providers(&self) -> Vec<(ProviderId, String)> {
        self.listed
            .iter()
            .filter_map(|id| {
                Some((
                    id.clone(),
                    self.providers.get(id)?.display_name().to_owned(),
                ))
            })
            .collect()
    }

    /// The registered providers that are switched on, in order. The
    /// settings name them; where they name none that is registered, the
    /// first registered one is on, so that there is always a source (as
    /// under `--demo`, whose made-up service no settings file names).
    ///
    /// One with a notice the user has not agreed to is off whatever the
    /// settings name, and never the one that stands in.
    fn on(&self) -> Vec<ProviderId> {
        let (enabled, agreed) = {
            let state = self.lock();
            let sources = &state.settings.sources;
            (sources.enabled.clone(), sources.agreed.clone())
        };
        let mut may_be_on = self
            .listed
            .iter()
            .filter(|id| !self.held_back(id, &agreed))
            .cloned();
        let on: Vec<ProviderId> = may_be_on
            .clone()
            .filter(|id| enabled.iter().any(|name| name == id.as_str()))
            .collect();
        if on.is_empty() {
            may_be_on.next().into_iter().collect()
        } else {
            on
        }
    }

    /// Whether a source has something to agree to that the user has not
    /// agreed to in the words it has now, going by the digests in
    /// `agreed`. Such a source is off and is asked nothing. Asks the
    /// provider, so the state must not be locked.
    fn held_back(&self, id: &ProviderId, agreed: &BTreeMap<String, String>) -> bool {
        self.providers
            .get(id)
            .and_then(|provider| provider.notice())
            .is_some_and(|words| !self.is_agreed(id, words, agreed))
    }

    /// Whether `agreed` has the digest of these words of a source.
    fn is_agreed(&self, id: &ProviderId, words: String, agreed: &BTreeMap<String, String>) -> bool {
        agreed
            .get(id.as_str())
            .is_some_and(|kept| kept == self.notices().of(id, words))
    }

    fn notices(&self) -> MutexGuard<'_, NoticeDigests> {
        self.notices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Writes which of this run's sources are switched on into the
    /// settings, in the order the sources are listed in. A name there
    /// that is no provider here stays as it is: it is one of another
    /// kind of run (the demo's, or an ordinary one's) and not this run's
    /// to switch off. So does one that is only off because the user has
    /// yet to agree to its notice.
    fn set_on(&self, now_on: &[ProviderId]) {
        let (enabled, agreed) = {
            let state = self.lock();
            let sources = &state.settings.sources;
            (sources.enabled.clone(), sources.agreed.clone())
        };
        let waits = |id: &ProviderId| {
            enabled.iter().any(|name| name == id.as_str()) && self.held_back(id, &agreed)
        };
        let here: Vec<String> = self
            .listed
            .iter()
            .filter(|id| now_on.contains(id) || waits(id))
            .map(|id| id.as_str().to_owned())
            .collect();
        self.change_settings(|settings| {
            let enabled = &mut settings.sources.enabled;
            enabled.retain(|name| !self.listed.iter().any(|id| id.as_str() == name));
            enabled.extend(here);
        });
    }

    /// Makes these the sources that are on, and does what follows from
    /// it. `before` is the source that was on show, and `new` the one
    /// that was just switched on, if one was.
    ///
    /// The switch itself is done when this returns. What has to be asked
    /// of the sources is asked on tasks of its own, since one may take
    /// its time: who is signed in to the new one, and what is needed.
    /// Each answer is told by its own event.
    fn switch_sources(
        &self,
        now_on: &[ProviderId],
        before: Option<ProviderId>,
        new: Option<&ProviderId>,
    ) {
        self.set_on(now_on);
        {
            // Who is signed in to a source that is off is nobody's to
            // say, an answer asked for while it was on included.
            let mut state = self.lock();
            for id in self.listed.iter().filter(|id| !now_on.contains(id)) {
                state.account_turn(id);
            }
        }
        if self.source() != before {
            self.emit(Event::SourceChanged);
        }
        if let Some(new) = new {
            // A sign-in kept from before it was switched off.
            let (app, new) = (self.clone(), new.clone());
            tokio::spawn(async move { app.refresh_account(&new).await });
        }
        let look = self.begin_look();
        let app = self.clone();
        tokio::spawn(async move { app.look(look).await });
    }

    /// The music source the window is showing: the one the settings
    /// name if it is switched on, and otherwise the first that is.
    /// `None` only where no provider is registered at all.
    pub fn source(&self) -> Option<ProviderId> {
        let current = self.lock().settings.sources.current.clone();
        let on = self.on();
        on.iter()
            .find(|id| id.as_str() == current)
            .or_else(|| on.first())
            .cloned()
    }

    /// Every registered music source and how it stands, in order.
    pub fn sources(&self) -> Vec<Source> {
        let on = self.on();
        let current = self.source();
        let (notes, folders, applications, agreed) = {
            let state = self.lock();
            (
                state.source_notes.clone(),
                state.settings.sources.folders.clone(),
                state.settings.sources.applications.clone(),
                state.settings.sources.agreed.clone(),
            )
        };
        self.listed
            .iter()
            .filter_map(|id| {
                let provider = self.providers.get(id)?;
                Some(Source {
                    id: id.clone(),
                    name: provider.display_name().to_owned(),
                    kind: provider.kind(),
                    on: on.contains(id),
                    current: current.as_ref() == Some(id),
                    sign_in: provider.sign_in_methods(),
                    account: self.account(id),
                    folders: provider
                        .plays_folders()
                        .then(|| folders.get(id.as_str()).cloned().unwrap_or_default()),
                    application: provider.application().map(|about| SourceApplication {
                        id: applications.get(id.as_str()).cloned().unwrap_or_default(),
                        about,
                    }),
                    notice: provider.notice().map(|words| SourceNotice {
                        agreed: self.is_agreed(id, words.clone(), &agreed),
                        words,
                    }),
                    note: notes.get(id).cloned().unwrap_or_default(),
                    account_streams: provider.account_streams(),
                    server: provider.server_sign_in(),
                    library: provider.library_sections(),
                    categories: provider.categories_name(),
                })
            })
            .collect()
    }

    /// What a source's categories are, in a word or two, where they are
    /// not the moods and genres of a music service: a server's folders,
    /// say ([`Provider::categories_name`]). Answered without asking the
    /// source anything, and for any registered one: a row of a source
    /// that is not on show is named by it too.
    pub fn categories_name(&self, provider: &ProviderId) -> Option<String> {
        self.providers.get(provider)?.categories_name()
    }

    /// The parts a source's library has, in the order to show them in
    /// ([`Provider::library_sections`]). Answered without asking the
    /// source anything; none for one that is not registered.
    pub fn library_sections(&self, provider: &ProviderId) -> Vec<LibrarySection> {
        self.providers
            .get(provider)
            .map(|provider| provider.library_sections())
            .unwrap_or_default()
    }

    /// Has a source look for what there is to sign in to and lists it:
    /// [`Provider::sign_in_choices`], for a source that lists
    /// [`SignInMethod::Pick`]. One of them is given back as
    /// [`Credentials::Choice`] in [`Command::SignIn`].
    ///
    /// **A look may be a search of the user's network.** Call this when
    /// the user opens the window to sign in to that source, or asks it
    /// to look again, and at no other time: nothing in the core calls
    /// it, not as azmusic starts and not on a timer. A source that is
    /// off is asked nothing, as ever, and neither is one that is not
    /// signed in to by picking.
    pub async fn sign_in_choices(
        &self,
        provider: &ProviderId,
    ) -> Result<Vec<SignInChoice>, CoreError> {
        let asked = self.provider(provider)?;
        if !self.on().contains(provider) {
            return Err(CoreError::SourceOff(asked.display_name().to_owned()));
        }
        if !asked.sign_in_methods().contains(&SignInMethod::Pick) {
            return Err(ProviderError::Unsupported(Capability::Auth).into());
        }
        Ok(asked.sign_in_choices().await?)
    }

    /// The music sources that can be installed beside azmusic and are
    /// not: the ones it knows of whose id no registered provider has.
    /// Something to show; azmusic installs none of them.
    pub fn add_ons(&self) -> Vec<AddOn> {
        KNOWN
            .into_iter()
            .filter(|add_on| !self.listed.iter().any(|id| id.as_str() == add_on.id))
            .collect()
    }

    /// Begins a sign-in that the user finishes in a web browser, and
    /// says where: [`Provider::sign_in_link`]. Signing in with
    /// [`Credentials::Link`] then waits for them.
    pub async fn sign_in_link(&self, provider: &ProviderId) -> Result<LinkSignIn, CoreError> {
        Ok(self.provider(provider)?.sign_in_link().await?)
    }

    /// Begins a sign-in whose page ends at an address the user copies
    /// back, and says the page: [`Provider::sign_in_page`]. Signing in
    /// with [`Credentials::Address`] finishes it.
    pub async fn sign_in_page(&self, provider: &ProviderId) -> Result<String, CoreError> {
        Ok(self.provider(provider)?.sign_in_page().await?)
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
    pub fn subscribe_from_the_start(&self) -> (Listener, Vec<String>) {
        let mut early = self
            .early_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let events = self.listen();
        (events, early.take().unwrap_or_default())
    }

    /// A new receiver, and the page last asked for before this was first
    /// called, for the one client that opens pages: the window.
    ///
    /// A link that starts azmusic is followed before there is a window,
    /// and so is that of a second launch while the first is starting.
    /// [`Event::OpenPageRequested`] is then heard by nobody. No request
    /// is both given here and still to come on the receiver.
    pub fn listen_for_pages(&self) -> (Listener, Option<PageRef>) {
        let mut early = self.early_page();
        let events = self.listen();
        let page = match std::mem::replace(&mut *early, EarlyPage::Heard) {
            EarlyPage::Kept(page) => Some(page),
            EarlyPage::None | EarlyPage::Heard => None,
        };
        (events, page)
    }

    fn early_page(&self) -> MutexGuard<'_, EarlyPage> {
        self.early_page
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The player's current state.
    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snapshot_of(&self.lock())
    }

    /// The queue's tracks, in order, as they are now. Asking costs nothing
    /// however long the queue is: see [`Queue::shared_tracks`].
    pub fn queue(&self) -> Arc<Vec<Track>> {
        self.lock().queue.shared_tracks()
    }

    /// Whether a provider can do something. `false` for a provider that
    /// is not registered.
    pub fn can(&self, provider: &ProviderId, capability: Capability) -> bool {
        self.providers
            .get(provider)
            .is_some_and(|provider| provider.capabilities().has(capability))
    }

    /// What a source has the search field say while it is empty, if it
    /// takes something other than words to look for
    /// ([`Provider::search_hint`]). The source is asked nothing for it.
    pub fn search_hint(&self, provider: &ProviderId) -> Option<String> {
        self.providers.get(provider)?.search_hint()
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
    /// that reads no browsers, and none for one the user has yet to
    /// agree to. Nothing is read to find this out.
    pub async fn sign_in_browsers(&self, provider: &ProviderId) -> Vec<Browser> {
        match self.provider(provider) {
            Ok(provider) => provider.sign_in_browsers().await,
            Err(_) => Vec::new(),
        }
    }

    /// Asks every provider that has accounts who is signed in, which is
    /// also when a sign-in kept from an earlier run is taken up. Listeners
    /// hear [`Event::AccountChanged`] for each one that changed. Call at
    /// start-up, from a task: a provider may need the network to answer.
    /// They are asked at the same time and each answer counts as it
    /// comes; this is done when all have answered.
    pub async fn refresh_accounts(&self) {
        let mut answers = JoinSet::new();
        for id in self.on() {
            let app = self.clone();
            answers.spawn(async move { app.refresh_account(&id).await });
        }
        all_heard(answers).await;
    }

    /// Asks one source who is signed in, if it has accounts. For whoever
    /// changed something the answer depends on, such as the application
    /// the source asks in the name of. One that is switched off is asked
    /// nothing, and its answer is dropped if it was switched off, or who
    /// is signed in was heard or asked again, while it was on its way.
    ///
    /// One that names nobody may have a sign-in kept and not have been
    /// able to take it up, as when azmusic starts before there is a
    /// network. It is asked again when it has answered something: see
    /// [`App::heard`].
    pub async fn refresh_account(&self, id: &ProviderId) {
        if self.ask_account(id).await {
            self.lock().ask_again(id, MORE_LOOKS);
        }
    }

    /// Does what [`App::refresh_account`] says, and answers whether the
    /// source was asked and named nobody.
    async fn ask_account(&self, id: &ProviderId) -> bool {
        let Some(provider) = self.providers.get(id) else {
            return false;
        };
        if !provider.capabilities().has(Capability::Auth) {
            return false;
        }
        // The turn is taken before looking whether the source is on: one
        // switched off after the look has then ended this turn.
        let turn = self.lock().account_turn(id);
        if !self.on().contains(id) {
            return false;
        }
        let account = provider.auth_state().await;
        let nobody = !matches!(account, AuthState::SignedIn(_));
        // Its notice may have changed, which switches it off as well.
        self.on().contains(id) && self.set_account_if(id, account, Some(turn)) && nobody
    }

    fn set_account(&self, provider: &ProviderId, account: AuthState) {
        self.set_account_if(provider, account, None);
    }

    /// Keeps who is signed in to a provider. An answer to a question
    /// asked at `turn` ([`State::account_turn`]) counts only if nothing
    /// has been asked or heard since. Says whether it counted.
    fn set_account_if(&self, provider: &ProviderId, account: AuthState, turn: Option<u64>) -> bool {
        let changed = {
            let mut state = self.lock();
            if turn.is_some_and(|turn| state.account_turns.get(provider) != Some(&turn)) {
                return false;
            }
            state.account_turn(provider);
            let before = state.accounts.insert(provider.clone(), account.clone());
            before.unwrap_or(AuthState::SignedOut) != account
        };
        if changed {
            self.emit(Event::AccountChanged(provider.clone()));
        }
        true
    }

    /// Passes a provider's answer on, taking note when it says the sign-in
    /// has run out: the account is then shown as expired everywhere.
    ///
    /// A provider may find its sign-in good again by itself, as a media
    /// server does that was away for a moment, or take a kept one up only
    /// now that there is a network. So the first thing one answers after
    /// it said that, after it could not be reached or after it was asked
    /// who is signed in and named nobody is taken as a reason to ask it
    /// again, on a task of its own. Naming nobody then is a reason to ask
    /// after its next answer too, [`MORE_LOOKS`] times in all for each of
    /// those and not at every answer: asking an add-on is a call to its
    /// program.
    fn heard<T>(
        &self,
        provider: &ProviderId,
        answer: Result<T, ProviderError>,
    ) -> Result<T, CoreError> {
        match &answer {
            Err(ProviderError::AuthExpired) => {
                self.set_account(provider, AuthState::Expired);
                self.lock().ask_again(provider, MORE_LOOKS);
            }
            Ok(_) => {
                let look = {
                    let mut state = self.lock();
                    let looks = state.ask_again.remove(provider);
                    looks.filter(|_| !state.somebody_in(provider) && !state.closing)
                };
                if let Some(looks) = look
                    && let Ok(runtime) = tokio::runtime::Handle::try_current()
                {
                    let (app, provider) = (self.clone(), provider.clone());
                    runtime.spawn(async move {
                        if app.ask_account(&provider).await {
                            app.lock().ask_again(&provider, looks - 1);
                        }
                    });
                }
            }
            Err(ProviderError::Network(_)) => {
                let mut state = self.lock();
                if !state.somebody_in(provider) {
                    state.ask_again(provider, MORE_LOOKS);
                }
            }
            Err(_) => {}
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

    /// The same in parts: how a section begins, or with `more` what
    /// follows an earlier answer that gave that. A long list is read as
    /// the user comes to its end, since all of it may be hundreds of
    /// requests.
    pub async fn library_part(
        &self,
        provider: &ProviderId,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart, CoreError> {
        let answer = self.provider(provider)?.library_part(section, more).await;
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
                let begun = self.move_and_begin(|state| {
                    state.queue.replace(tracks, start);
                    state.queue_epoch += 1;
                    Some(true)
                });
                self.load(begun).await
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
                let begun = self.move_and_begin(|state| state.queue.jump(index).map(|_| true));
                self.load(begun).await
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
                let (own_player, generation) = {
                    let mut state = self.lock();
                    state.queue.clear();
                    state.queue_epoch += 1;
                    // Drops a track that is still being found.
                    state.load_generation += 1;
                    state.status = PlayerStatus::Stopped;
                    state.engine_unloaded();
                    (state.own_player_over(), state.load_generation)
                };
                self.emit(Event::QueueChanged);
                self.emit_player();
                let_go(own_player).await;
                Ok(self.silence(generation)?)
            }
            Command::StartRadio(track) => self.start_radio(track).await,
            Command::OpenLink(link) => {
                let result = self.open_link(&link).await;
                if let Err(error) = &result {
                    self.emit_error(error.to_string());
                }
                result
            }
            Command::Play => self.steer(SessionCommand::Play).await,
            Command::Pause => self.steer(SessionCommand::Pause).await,
            Command::TogglePlayPause => {
                let (status, moved, begun) = {
                    let mut state = self.lock();
                    let status = state.status;
                    // Nothing loaded: start the queue if there is one, at
                    // its first track if it has only been added to.
                    let stopped = status == PlayerStatus::Stopped;
                    let moved = stopped
                        && state.queue.current().is_none()
                        && state.queue.skip_next().is_some();
                    let begun = stopped.then(|| state.begin_load(true)).flatten();
                    (status, moved, begun)
                };
                if moved {
                    self.emit(Event::QueueChanged);
                }
                match status {
                    PlayerStatus::Playing | PlayerStatus::Loading => {
                        self.steer(SessionCommand::Pause).await
                    }
                    PlayerStatus::Paused => self.steer(SessionCommand::Play).await,
                    PlayerStatus::Stopped => self.load(begun).await,
                }
            }
            Command::Stop => {
                let (own_player, generation) = {
                    let mut state = self.lock();
                    // Drops a track that is still being found, which would
                    // otherwise start playing after the stop.
                    state.load_generation += 1;
                    state.status = PlayerStatus::Stopped;
                    state.engine_unloaded();
                    (state.own_player_over(), state.load_generation)
                };
                self.emit_player();
                let_go(own_player).await;
                Ok(self.silence(generation)?)
            }
            Command::Next => {
                let begun = self.move_and_begin(|state| state.queue.skip_next().map(|_| true));
                if begun.is_none() {
                    // At the end: with autoplay, move on once more arrives.
                    self.request_extension(false, Then::Advance);
                }
                self.load(begun).await
            }
            Command::Previous => {
                // Like most players: go back to the start of the track first,
                // and to the previous track only when already near the start.
                // With nothing loaded there is no start to go back to,
                // wherever the track had got to before it was stopped.
                let restart = {
                    let state = self.lock();
                    // A broadcast has no start to go back to.
                    state.status != PlayerStatus::Stopped
                        && state.position > Duration::from_secs(3)
                        && !state.live
                };
                if restart {
                    return self.steer(SessionCommand::Seek(Duration::ZERO)).await;
                }
                let begun = self.move_and_begin(|state| state.queue.skip_previous().map(|_| true));
                self.load(begun).await
            }
            Command::Seek(position) => self.steer(SessionCommand::Seek(position)).await,
            Command::SetVolume(volume) => {
                // The engine is told whatever is playing: it plays the
                // next track that is a stream.
                self.engine.set_volume(volume)?;
                let (volume, own_player) = {
                    let mut state = self.lock();
                    state.volume = volume.clamp(0.0, 1.0);
                    state.settings.playback.volume = state.volume;
                    let own = state.own_player.as_ref();
                    (state.volume, own.map(|own| own.session.clone()))
                };
                self.emit_player();
                self.emit(Event::SettingsChanged);
                if let Some(session) = own_player {
                    session.command(SessionCommand::SetVolume(volume)).await?;
                }
                Ok(())
            }
            Command::SetSpeed(speed) => {
                // The speed is kept for the next song; a broadcast that
                // is playing stays at the normal one, and the engine is
                // not set to another for a moment either.
                let live = self.lock().live;
                if live {
                    if !SPEED_RANGE.contains(&speed) {
                        return Err(AudioError::InvalidValue(format!(
                            "speed {speed} is outside {} to {}",
                            SPEED_RANGE.start(),
                            SPEED_RANGE.end()
                        ))
                        .into());
                    }
                } else {
                    self.engine.set_speed(speed)?;
                }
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
            Command::SetSourceEnabled { provider, on } => {
                self.known(&provider)?;
                let agreed = self.lock().settings.sources.agreed.clone();
                if self.held_back(&provider, &agreed) {
                    if on {
                        let name = self.known(&provider)?.display_name().to_owned();
                        self.emit_error(CoreError::NotAgreed(name).to_string());
                    } else {
                        // It is off already. This is so that agreeing to
                        // it is all that would switch it on again.
                        self.change_settings(|settings| {
                            let enabled = &mut settings.sources.enabled;
                            enabled.retain(|name| name != provider.as_str());
                        });
                    }
                    return Ok(());
                }
                let before = self.source();
                let mut now_on = self.on();
                now_on.retain(|id| id != &provider);
                if on {
                    now_on.push(provider.clone());
                } else if now_on.is_empty() {
                    self.emit_error("One music source has to stay switched on.".to_owned());
                    return Ok(());
                }
                self.switch_sources(&now_on, before, on.then_some(&provider));
                Ok(())
            }
            Command::AgreeToSource { provider, notice } => {
                let source = self.known(&provider)?;
                if source.notice().as_ref() != Some(&notice) {
                    self.emit_error(format!(
                        "What {} says about itself has changed, so nothing was switched on. Read \
                         it again in the settings.",
                        source.display_name()
                    ));
                    return Ok(());
                }
                // What is on before the agreement is kept: a source the
                // settings name already is on from that moment.
                let before = self.source();
                let mut now_on = self.on();
                let digest = self.notices().of(&provider, notice).to_owned();
                self.change_settings(|settings| {
                    settings
                        .sources
                        .agreed
                        .insert(provider.as_str().to_owned(), digest);
                });
                if !now_on.contains(&provider) {
                    now_on.push(provider.clone());
                }
                self.switch_sources(&now_on, before, Some(&provider));
                Ok(())
            }
            Command::SetCurrentSource(provider) => {
                self.known(&provider)?;
                if !self.on().contains(&provider) {
                    return Ok(());
                }
                let before = self.source();
                self.change_settings(|settings| {
                    settings.sources.current = provider.as_str().to_owned();
                });
                if self.source() != before {
                    self.emit(Event::SourceChanged);
                }
                Ok(())
            }
            Command::SetSourceFolders { provider, folders } => {
                if !self.known(&provider)?.plays_folders() {
                    return Ok(());
                }
                self.change_settings(|settings| {
                    settings
                        .sources
                        .folders
                        .insert(provider.as_str().to_owned(), folders);
                });
                Ok(())
            }
            Command::SetSourceApplication { provider, id } => {
                if self.known(&provider)?.application().is_none() {
                    return Ok(());
                }
                let id = id.trim().to_owned();
                if !id.is_empty() && !is_application_id(&id) {
                    self.emit_error(
                        "That is not the id of an application: it is letters and digits, without spaces."
                            .to_owned(),
                    );
                    return Ok(());
                }
                self.change_settings(|settings| {
                    let applications = &mut settings.sources.applications;
                    if id.is_empty() {
                        applications.remove(provider.as_str());
                    } else {
                        applications.insert(provider.as_str().to_owned(), id);
                    }
                });
                Ok(())
            }
            Command::SetSourceNote { provider, note } => {
                self.known(&provider)?;
                let note = note.trim().to_owned();
                let changed = {
                    let mut state = self.lock();
                    let before = if note.is_empty() {
                        state.source_notes.remove(&provider)
                    } else {
                        state.source_notes.insert(provider, note.clone())
                    };
                    before.unwrap_or_default() != note
                };
                if changed {
                    self.emit(Event::SourceNoteChanged);
                }
                Ok(())
            }
            Command::NoteSourceRefreshed(provider) => {
                self.known(&provider)?;
                self.emit(Event::SourceRefreshed(provider));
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
                    // The old app had one source and no word for the
                    // others: which are on, their folders and their
                    // applications stay as they are.
                    settings.sources = before.sources;
                    // Nor for saving songs, or for what the user agreed
                    // to about it.
                    settings.offline = before.offline;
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
                let source = self.provider(&provider)?;
                let turn = self.lock().account_turn(&provider);
                let now = source.auth_state().await;
                self.set_account_if(&provider, now, Some(turn));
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
                // The saved copy and the offline playlists list the track
                // as it was when it got there: they are told too.
                if let Some(store) = self.offline.clone() {
                    let track = track.clone();
                    let _ = off_the_workers(move || store.set_like(&track, status)).await;
                }
                self.emit(Event::Rated { track, status });
                Ok(())
            }
            Command::AddToPlaylist { playlist, tracks } => {
                // An offline playlist is added to with what is known of
                // each track, and what is added is saved.
                if let Some(store) = self.offline_for(playlist.provider()) {
                    let tracks = self.known_offline(&store, &tracks)?;
                    return self.add_to_offline_playlist(playlist, tracks).await;
                }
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
                if let Some(store) = self.offline_for(&provider) {
                    let tracks = self.known_offline(&store, &tracks)?;
                    return self.create_offline_playlist(title, tracks).await;
                }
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
            Command::SaveTracks(tracks) => self.save_tracks(tracks),
            Command::RemoveSaved(tracks) => self.remove_saved(tracks).await,
            Command::CancelSaves => {
                self.cancel_saves();
                Ok(())
            }
            Command::CreateOfflinePlaylist { title, tracks } => {
                self.create_offline_playlist(title, tracks).await
            }
            Command::AddToOfflinePlaylist { playlist, tracks } => {
                self.add_to_offline_playlist(playlist, tracks).await
            }
            Command::SetOfflineQuality(quality) => {
                self.change_settings(|settings| settings.offline.quality = quality);
                Ok(())
            }
            Command::AnswerSaveNotice { provider, agreed } => {
                self.answer_save_notice(&provider, agreed)
            }
            Command::SetSubscribed { podcast, on } => self.set_subscribed(podcast, on).await,
            Command::ImportSubscriptions { provider, file } => {
                self.import_subscriptions(provider, &file).await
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
    /// that takes it, or the service takes it and has no sign-in at all;
    /// with the setting off the service is asked nothing.
    ///
    /// It is told from a task of its own, so playback never waits for it,
    /// and a failure is only logged: the listener asked for music.
    fn track_started(&self) {
        let track = {
            let mut state = self.lock();
            // The number of the load was raised as azmusic began to
            // close, and the track that plays on is no new play.
            if state.closing {
                return;
            }
            let Some(track) = state.play_started() else {
                return;
            };
            let signed_in = matches!(
                state.accounts.get(track.provider()),
                Some(AuthState::SignedIn(_))
            );
            if !state.settings.playback.report_plays {
                return;
            }
            (track, signed_in)
        };
        let (track, signed_in) = track;
        let Ok(provider) = self.provider(track.provider()) else {
            return;
        };
        let capabilities = provider.capabilities();
        // A source nobody can sign in to is told as nobody: a directory
        // of radio stations counts how often each is listened to.
        let nobody_to_be = !capabilities.has(Capability::Auth);
        if !capabilities.has(Capability::PlayReporting) || !(signed_in || nobody_to_be) {
            return;
        }
        let provider = provider.clone();
        tokio::spawn(async move {
            if let Err(error) = provider.report_played(&track).await {
                tracing::debug!(%track, %error, "could not tell the service what was played");
            }
        });
    }

    /// Feeds one audio engine event into the core and waits for all that
    /// follows from it, a track it begins to load included. Public so
    /// tests can drive the core deterministically; the listener task does
    /// not wait ([`App::spawn_engine_listener`]).
    pub async fn on_audio_event(&self, event: AudioEvent) {
        if let Some(begun) = self.take_in(event) {
            // A failure has already been reported by `finish_load`.
            let _ = self.finish_load(begun).await;
        }
    }

    /// Takes in one audio engine event, without waiting for anything. If
    /// it means that another track is to be loaded, the load is begun
    /// and handed back for the caller to finish.
    fn take_in(&self, event: AudioEvent) -> Option<Begun> {
        // The current track is not the engine's: whatever this is, it was
        // true of a stream from before.
        if self.lock().own_player.is_some() {
            return None;
        }
        match event {
            AudioEvent::State(engine_state) => {
                {
                    let mut state = self.lock();
                    if engine_state == EngineState::Idle {
                        // While a track is being resolved the engine is
                        // idle, but the user should keep seeing "loading".
                        // And it was idle before it was handed the stream
                        // it has yet to say a word of. It is so for a
                        // moment, too, between an address that turns out
                        // to be a playlist and what that names.
                        if state.status == PlayerStatus::Loading
                            || state.buffering
                            || state.unheard
                            || state.awaiting()
                        {
                            return None;
                        }
                    } else if state.unloaded {
                        // Said of a stream the core has stopped since.
                        // Taking "buffering" from it would show a track
                        // loading that nothing will ever load.
                        return None;
                    } else {
                        state.unheard = false;
                    }
                    state.buffering = engine_state == EngineState::Buffering;
                    state.status = match engine_state {
                        EngineState::Idle => PlayerStatus::Stopped,
                        // A track that was paused, or loaded to wait
                        // paused, is not about to play.
                        EngineState::Buffering => state.waiting_status(),
                        EngineState::Playing => PlayerStatus::Playing,
                        EngineState::Paused => PlayerStatus::Paused,
                    };
                    match engine_state {
                        // A track that goes on from where it was left is
                        // sent there as it starts. Told while the state
                        // is held, so that it cannot reach a stream
                        // loaded since.
                        EngineState::Playing => {
                            if let Some(place) = state.listening_began() {
                                let _ = self.engine.seek(place);
                            }
                        }
                        EngineState::Paused => state.paused_here(),
                        EngineState::Idle | EngineState::Buffering => {}
                    }
                }
                self.emit_player();
                if engine_state == EngineState::Playing {
                    self.track_started();
                }
                // The track has started, so the engine can now be told
                // what follows it, if that is known and settled.
                self.queue_ahead(None);
                None
            }
            AudioEvent::Position(position) => {
                {
                    let mut state = self.lock();
                    // A position still on its way from the track before
                    // would show under the one being loaded.
                    if state.status == PlayerStatus::Loading || state.unheard || state.awaiting() {
                        return None;
                    }
                    state.position = position;
                    state.heard_so_far(position);
                }
                self.emit(Event::Position(position));
                None
            }
            AudioEvent::Duration(duration) => {
                {
                    let mut state = self.lock();
                    // A length still on its way from the track before
                    // would show under this one. Unlike a position it is
                    // said once, and may be said before the track plays:
                    // a track that is loading is no reason to drop it.
                    if state.engine_is_behind() {
                        return None;
                    }
                    // A broadcast has no length, whatever the engine made
                    // of what it has read of one so far.
                    if state.live {
                        return None;
                    }
                    state.duration = Some(duration);
                }
                self.emit_player();
                None
            }
            AudioEvent::Finished => {
                let generation = {
                    let state = self.lock();
                    // The end of a stream the core has stopped or loaded
                    // another over since: that track was moved on from
                    // already, by whoever chose something else.
                    if state.engine_is_behind() {
                        return None;
                    }
                    (!state.live).then_some(state.load_generation)
                };
                match generation {
                    Some(generation) => self.track_ended(generation),
                    None => {
                        self.broadcast_ended();
                        None
                    }
                }
            }
            AudioEvent::Advanced(url) => {
                /// What the engine moving on by itself means.
                enum Moved {
                    /// It went on to the track the core had queued.
                    AsAsked,
                    /// It went on to something the core has since taken
                    /// back, or never queued, while this was the load
                    /// ([`State::load_generation`]).
                    Unasked(u64),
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
                        // The track before played to its end.
                        state.leave_at_the_end();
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
                        // played: silence it. What it went on from
                        // had ended.
                        state.leave_at_the_end();
                        state.engine_unloaded();
                        let _ = self.engine.stop();
                        Moved::Unasked(state.load_generation)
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
                        self.listen_to_what_followed();
                        // As after any load: if this is the last track,
                        // find what follows, and find the next stream.
                        self.request_extension(false, Then::Nothing);
                        self.prepare_next();
                        None
                    }
                    Moved::Unasked(generation) => {
                        tracing::debug!("the engine moved on to a stream that was taken back");
                        self.track_ended(generation)
                    }
                    Moved::Stale => None,
                }
            }
            AudioEvent::Failed(error) => {
                // A stream found earlier can stop working before the time
                // it gave. If one failed to open, look for the track afresh
                // once before giving up.
                let (again, generation) = {
                    let mut state = self.lock();
                    let state = &mut *state;
                    // The failure of a stream the core has stopped or
                    // loaded another over since. It is nothing to stop
                    // the new track for, and nothing to tell: nobody is
                    // waiting for the old one.
                    if state.engine_is_behind() {
                        tracing::debug!(%error, "a stream that was let go of failed");
                        return None;
                    }
                    let stale = state.reused_stream
                        && state.status != PlayerStatus::Stopped
                        && state.position < Duration::from_secs(1);
                    state.reused_stream = false;
                    // A failure stops playback: it does not skip to what
                    // the engine had queued. An engine drops that itself
                    // when a stream fails; it is stopped below to make
                    // sure of it.
                    state.engine_unloaded();
                    let current = state.queue.current().map(|track| track.id.clone());
                    let again = match current {
                        Some(id) if stale => {
                            // The same play, begun again with another
                            // stream: if it was noted as started, the
                            // load about to be made is noted too.
                            if state.play_noted == Some(state.load_generation) {
                                state.play_noted = Some(state.load_generation + 1);
                            }
                            state.streams.forget(&id);
                            state.begin_load(state.status != PlayerStatus::Paused)
                        }
                        _ => None,
                    };
                    if again.is_none() {
                        state.status = PlayerStatus::Stopped;
                    }
                    (again, state.load_generation)
                };
                if let Some(begun) = &again {
                    tracing::info!(%error, "a stream found earlier no longer works; looking again");
                    self.load_begun(begun);
                } else {
                    self.emit_player();
                    self.emit_error(error.to_string());
                    let _ = self.silence(generation);
                }
                again
            }
        }
    }

    /// A broadcast came to an end, which it has none of: the station
    /// stopped sending, or the line to it broke. Playback stops and the
    /// user is told, once. It does not move on down the queue as after a
    /// song: nothing was listened to the end, and what follows a station
    /// in a queue is as a rule another station, not what comes next.
    /// Pressing play asks for the station again.
    fn broadcast_ended(&self) {
        let (title, generation) = {
            let mut state = self.lock();
            // The engine may have been stopped, or handed another stream,
            // between the look that brought this and now.
            if state.engine_is_behind() || !state.live {
                return;
            }
            state.status = PlayerStatus::Stopped;
            state.reused_stream = false;
            state.engine_unloaded();
            let title = state.queue.current().map(|track| track.title.clone());
            (title, state.load_generation)
        };
        self.emit_player();
        self.emit_error(match title {
            Some(title) => format!("{title} stopped sending. Start it again to go on listening."),
            None => "The station stopped sending. Start it again to go on listening.".to_owned(),
        });
        let _ = self.silence(generation);
    }

    /// The current track played to its end and the engine has nothing
    /// loaded: moves on to the track that follows and begins to load it,
    /// which the caller is to finish, or waits for more.
    ///
    /// `generation` is the load ([`State::load_generation`]) the track
    /// that ended was played under. If something else has been loaded or
    /// stopped since, the queue was moved on by whoever did that, and is
    /// not moved again.
    fn track_ended(&self, generation: u64) -> Option<Begun> {
        let (mut begun, to_silence) = {
            let mut state = self.lock();
            // Nor is it moved once azmusic is closing: nothing follows.
            if state.load_generation != generation || state.closing {
                return None;
            }
            state.leave_at_the_end();
            state.queued_next = None;
            let moved = state.queue.advance().is_some();
            // Nothing follows, so nothing may play on, whatever the engine
            // has in hand.
            let to_silence = !moved && !state.unloaded;
            if to_silence {
                state.status = PlayerStatus::Stopped;
                state.engine_unloaded();
            }
            // Sent to its very end while paused, it leaves the next paused,
            // as an engine that goes on by itself does.
            let play = state.status != PlayerStatus::Paused;
            let begun = if moved { state.begin_load(play) } else { None };
            (begun, to_silence)
        };
        if let Some(begun) = &mut begun {
            self.emit(Event::QueueChanged);
            self.emit_player();
            // Left to `finish_load`: an engine may play out the sound it
            // still holds, close to half a second of it, before it answers.
            begun.to_silence = true;
        } else {
            // With more tracks on their way "loading" is shown until they
            // arrive.
            let waits = self.request_extension(false, Then::AdvanceAndWait(generation));
            if waits.is_some() || to_silence {
                self.emit_player();
            }
            if to_silence {
                // To wait is a load of its own, and what may be stopped is
                // the engine as that left it.
                let _ = self.silence(waits.unwrap_or(generation));
            }
        }
        begun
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
            || state.closing
            // The engine has nothing loaded for the next track to follow,
            // or has yet to start on what it was handed.
            || state.own_player.is_some()
            || state.unloaded
            || state.unheard
            // A broadcast never ends, so nothing follows it by itself.
            || state.live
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
        // Nor is one handed over to follow a song: the engine would open
        // it now, and the station would be listened to, unheard, until
        // the song ends. It is loaded when it is its turn.
        if stream.live {
            return;
        }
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

    /// Asks the window to open a page, and keeps the request for it while
    /// there is no window yet.
    fn show_page(&self, page: PageRef) -> Result<(), CoreError> {
        // Held while the event is sent, so that the window's receiver
        // either is given this page with it or hears it, not both.
        let mut early = self.early_page();
        if !matches!(*early, EarlyPage::Heard) {
            *early = EarlyPage::Kept(page.clone());
        }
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

    /// Moves the queue and begins to load the track it is then on, with
    /// the state held from the one to the other: [`State::begin_load`]
    /// says why. `change` moves the queue and says whether the track is
    /// to play (`true`) or to wait paused; `None` if it changed nothing,
    /// and nothing is then begun.
    ///
    /// Listeners hear that the queue changed. The load is the caller's
    /// to carry on with ([`App::load`]).
    fn move_and_begin(&self, change: impl FnOnce(&mut State) -> Option<bool>) -> Option<Begun> {
        let (changed, begun) = {
            let mut state = self.lock();
            match change(&mut state) {
                Some(play) => (true, state.begin_load(play)),
                None => (false, None),
            }
        };
        if changed {
            self.emit(Event::QueueChanged);
        }
        begun
    }

    /// Carries a load that has begun to its end: resolves the track and
    /// hands it to the engine. With none begun there is nothing to do.
    ///
    /// A failure is returned to the caller and also sent as an
    /// [`Event::Error`], so the window shows it whichever client asked: a
    /// media key pressed through MPRIS has nowhere else to report it.
    ///
    /// Finding the stream can take seconds. If something else is asked for
    /// meanwhile (another track, a stop, an emptied queue), the answer is
    /// dropped rather than played over what the user chose since.
    async fn load(&self, begun: Option<Begun>) -> Result<(), CoreError> {
        match begun {
            Some(begun) => {
                self.load_begun(&begun);
                self.finish_load(begun).await
            }
            None => Ok(()),
        }
    }

    /// Tells listeners of a load that has begun, and silences the track
    /// before.
    fn load_begun(&self, begun: &Begun) {
        self.emit_player();
        // The track before must not play on under the new one's name while
        // the new one is found. A failure here changes nothing: the new
        // stream replaces whatever is loaded.
        let _ = self.silence(begun.generation);
    }

    /// Stops the engine for the load or the stop that made `generation`
    /// the last ([`State::load_generation`]), which has already noted the
    /// engine as unloaded.
    ///
    /// The state is not held meanwhile, or whoever asks how the player
    /// stands, the window as it draws among them, waits too: an engine
    /// may play out the sound it still holds before it answers a stop.
    ///
    /// The engine is told a moment after the state was changed, and
    /// something else may have been asked for in that moment. Whoever
    /// asked then sees to the engine, and may have handed it a stream by
    /// now, which a stop come late would end: so this one is left out.
    fn silence(&self, generation: u64) -> Result<(), AudioError> {
        let _turn = self.engine_turn();
        if self.lock().load_generation != generation {
            return Ok(());
        }
        self.engine.stop()
    }

    /// Finds the stream of a track whose load has begun and hands it to
    /// the engine, or the track to its provider's own player. The half of
    /// a load that waits for a service; whoever must not wait runs it on a
    /// task of its own.
    async fn finish_load(&self, begun: Begun) -> Result<(), CoreError> {
        let Begun {
            track,
            generation,
            own_player,
            to_silence,
        } = begun;
        let_go(own_player).await;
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
        // A track that ended has no more to say, yet the engine is stopped
        // all the same: of a list of several songs it goes on to the next.
        // It may take as long over that as the last sound lasts, which is
        // time the wait can pass in too. Nothing is asked for before both
        // are over: asking a provider with a player of its own is playing.
        //
        // Stopped here and not on a thread for what blocks: there are few
        // of those, and while others hold them all the list would play on
        // and the next song stand still.
        let over = wait.map(|wait| tokio::time::Instant::now() + wait);
        if to_silence {
            // As in `load_begun`, a failure changes nothing.
            let _ = self.silence(generation);
        }
        if let Some(over) = over {
            tokio::time::sleep_until(over).await;
            if self.lock().load_generation != generation {
                return Ok(());
            }
        }

        // Where it goes on from, for a track whose source keeps that:
        // asked beside the load, which waits for no answer about it.
        self.follow_place(&track.id, generation);

        let found = if self.plays_by_itself(&track) {
            self.play_with(&track).await
        } else {
            match self.stream_for(&track).await {
                Ok((stream, reused)) => Ok(Found::Stream(stream, reused)),
                // It was to play from its saved file, the file has gone,
                // and its provider plays in a player of its own: now
                // that it is the track's turn, that player is asked.
                Err(_) if self.plays_by_itself(&track) => self.play_with(&track).await,
                Err(error) => Err(error),
            }
        };
        let result = match found {
            // An answer, or a failure, about what is no longer wanted.
            found if self.lock().load_generation != generation => {
                if let Ok(Found::Session(session)) = found {
                    let_go(Some(session)).await;
                }
                return Ok(());
            }
            Ok(Found::Stream(stream, reused)) => self.load_stream(&stream, reused, generation),
            Ok(Found::Session(session)) => self.begin_session(session, generation).await,
            Err(error) => Err(error),
        };
        match result {
            // Something else was asked for at the last moment.
            Ok(false) => Ok(()),
            Ok(true) => {
                // Now that this track has its stream, find the next one's.
                self.prepare_next();
                Ok(())
            }
            Err(error) => {
                let own_player = {
                    let mut state = self.lock();
                    // The provider's player may have failed, or been left
                    // for something else, while it was being started.
                    // Then that has been seen to, and is not to be undone.
                    if state.load_generation != generation || state.status == PlayerStatus::Stopped
                    {
                        return Err(error);
                    }
                    state.status = PlayerStatus::Stopped;
                    state.finding = None;
                    state.own_player_over()
                };
                self.emit_player();
                self.emit_error(error.to_string());
                let_go(own_player).await;
                Err(error)
            }
        }
    }

    /// Hands the engine the stream of the track being loaded, to play or
    /// to wait paused as was last said ([`State::to_play`]). `false` if
    /// something else was asked for at the last moment.
    ///
    /// The engine may take a second over a load: before it opens a
    /// stream it closes one that came in pieces. The state is not held
    /// meanwhile, so the player can be asked and steered; the engine's
    /// turn is, so that another load or a stop of the engine comes
    /// wholly before or after. Whether this load is still the one wanted
    /// is looked at before the engine is told and again after.
    fn load_stream(
        &self,
        stream: &StreamDescriptor,
        reused: bool,
        generation: u64,
    ) -> Result<bool, CoreError> {
        let _turn = self.engine_turn();
        let play = {
            let mut state = self.lock();
            if state.load_generation != generation {
                return Ok(false);
            }
            // Noted before the engine is told: what it says of this
            // stream may be heard before it has answered. Until it has
            // said a first word of it, an end or a failure it tells of
            // is the stream before's (`unheard`).
            state.unloaded = false;
            state.unheard = true;
            state.buffering = true;
            state.taken_back = None;
            state.reused_stream = reused;
            state.live = stream.live;
            // A broadcast plays at normal speed: faster, it runs out of
            // what the station has sent; slower, it falls behind for good.
            let speed = match (stream.live, state.at_normal_speed) {
                (true, false) => Some(1.0),
                (false, true) => Some(state.speed),
                _ => None,
            };
            state.at_normal_speed = stream.live;
            (state.to_play, speed)
        };
        let (play, speed) = play;
        if let Some(speed) = speed
            && let Err(error) = self.engine.set_speed(speed)
        {
            tracing::debug!(%error, "could not set the speed for the stream");
        }
        let loaded = self.engine.load(stream, play);
        let mut resume = {
            let mut state = self.lock();
            if state.load_generation != generation {
                // Something else was asked for while the engine was at
                // it. Whoever asked has noted the engine as unloaded
                // and waits for this turn to tell it anything, so the
                // stream in it is this one, which nobody wants.
                let unwanted = state.unloaded;
                drop(state);
                if unwanted {
                    let _ = self.engine.stop();
                }
                loaded?;
                return Ok(false);
            }
            if let Err(error) = loaded {
                state.engine_unloaded();
                return Err(error.into());
            }
            state.finding = None;
            // A Play or a Pause made while the engine was at it had
            // nothing loaded to reach, and was kept.
            (state.to_play != play).then_some(state.to_play)
        };
        // From the moment the state was let go a Play or a Pause goes to
        // the engine by itself (`steer`), and may get there before what
        // was kept does, which would then be the engine's last word. So
        // what was last said is looked at again after each telling, and
        // told if it is another by then. A press after the last look
        // reaches the engine after the last telling.
        while let Some(play) = resume {
            let told = if play {
                self.engine.play()
            } else {
                self.engine.pause()
            };
            if let Err(error) = told {
                tracing::debug!(%error, "could not tell the engine what was said while it loaded");
                break;
            }
            let state = self.lock();
            // With something else asked for, whoever asked sees to the
            // engine, once this turn is over.
            let still = state.load_generation == generation;
            resume = (still && state.to_play != play).then_some(state.to_play);
        }
        Ok(true)
    }

    /// Whether a track plays in its provider's own player, and so is
    /// asked for only when it is its turn. A track that was saved plays
    /// from its file in the engine, whatever its provider plays in.
    fn plays_by_itself(&self, track: &Track) -> bool {
        self.has_own_player(track.id.provider()) && !self.is_saved(&track.id)
    }

    /// Whether a provider plays in a player of its own.
    fn has_own_player(&self, provider: &ProviderId) -> bool {
        self.providers
            .get(provider)
            .is_some_and(|provider| provider.capabilities().has(Capability::OwnPlayer))
    }

    /// Asks a provider that has a player of its own to play a track. It
    /// may still give a stream, which then plays in the engine but is not
    /// kept for another time.
    async fn play_with(&self, track: &Track) -> Result<Found, CoreError> {
        let provider = self.provider(track.id.provider())?;
        let options = self.resolve_options(track);
        tracing::debug!(track = %track.id, "asking for the provider's own player");
        Ok(match provider.playback(&track.id, &options).await? {
            Playback::Stream(stream) => Found::Stream(stream, false),
            Playback::Session(session) => Found::Session(Arc::from(session)),
        })
    }

    /// Plays the track being loaded in its provider's own player, or
    /// has it wait there paused, as was last said ([`State::to_play`]).
    /// `false` if something else was asked for at the last moment.
    async fn begin_session(
        &self,
        session: Arc<dyn PlayerSession>,
        generation: u64,
    ) -> Result<bool, CoreError> {
        let (listening, over) = watch::channel(());
        let volume = {
            let mut state = self.lock();
            (state.load_generation == generation).then(|| {
                state.own_player = Some(OwnPlayer {
                    generation,
                    session: session.clone(),
                    _listening: listening,
                });
                // From here on a Play or a Pause reaches the player.
                state.finding = None;
                state.reused_stream = false;
                state.volume
            })
        };
        let Some(volume) = volume else {
            let_go(Some(session)).await;
            return Ok(false);
        };
        self.listen_to(session.clone(), generation, over);
        session.command(SessionCommand::SetVolume(volume)).await?;
        // Asked only now: a pause may have come while the player was
        // found, or while it was told how loud to be.
        let play = {
            let state = self.lock();
            // Unless the player has failed already, or was let go of.
            if state.own_player.as_ref().map(|own| own.generation) != Some(generation) {
                return Ok(false);
            }
            state.to_play
        };
        if play {
            session.command(SessionCommand::Play).await?;
            return Ok(true);
        }
        // Nothing has been started, so nothing will say so.
        {
            let mut state = self.lock();
            if state.own_player.as_ref().map(|own| own.generation) != Some(generation) {
                return Ok(false);
            }
            state.status = PlayerStatus::Paused;
        }
        self.emit_player();
        Ok(true)
    }

    /// Starts the task that feeds what the provider's player reports into
    /// the core, until the core lets go of it.
    fn listen_to(
        &self,
        session: Arc<dyn PlayerSession>,
        generation: u64,
        mut over: watch::Receiver<()>,
    ) {
        let app = self.clone();
        tokio::spawn(async move {
            loop {
                // Only the wait is given up when the core lets go, never
                // what an event has set going, such as the next load.
                let event = tokio::select! {
                    biased;
                    _ = over.changed() => return,
                    event = session.next_event() => event,
                };
                app.on_session_event(generation, event).await;
            }
        });
    }

    /// Takes in one thing the provider's own player reports about the
    /// load `generation`.
    async fn on_session_event(&self, generation: u64, event: SessionEvent) {
        /// What a report leaves to be done once the state is let go of.
        enum Then {
            Nothing,
            /// Tell listeners what the player is doing.
            Tell,
            /// Tell them where in the track it is.
            TellPosition(Duration),
            /// The track has played to its end.
            MoveOn(Option<Arc<dyn PlayerSession>>),
            /// The track cannot be played.
            GiveUp(Option<Arc<dyn PlayerSession>>, ProviderError),
        }
        let mut playing = false;
        // Where the player is to be sent, for a track that goes on from
        // where it was left.
        let mut resume = None;
        let then = {
            let mut state = self.lock();
            let state = &mut *state;
            if state.own_player.as_ref().map(|own| own.generation) != Some(generation) {
                return;
            }
            let mut turned = |status: PlayerStatus| {
                if state.status == status {
                    return Then::Nothing;
                }
                state.status = status;
                Then::Tell
            };
            match event {
                SessionEvent::Buffering => turned(PlayerStatus::Loading),
                SessionEvent::Playing => {
                    playing = true;
                    let then = turned(PlayerStatus::Playing);
                    resume = state.listening_began().and_then(|place| {
                        let own = state.own_player.as_ref()?;
                        Some((own.session.clone(), place))
                    });
                    then
                }
                SessionEvent::Paused => {
                    let then = turned(PlayerStatus::Paused);
                    state.paused_here();
                    then
                }
                SessionEvent::Position(position) => {
                    state.position = position;
                    state.heard_so_far(position);
                    Then::TellPosition(position)
                }
                SessionEvent::Duration(duration) => {
                    state.duration = Some(duration);
                    Then::Tell
                }
                SessionEvent::Finished => {
                    state.leave_at_the_end();
                    // Unless something follows, which is seen to below.
                    state.status = PlayerStatus::Stopped;
                    Then::MoveOn(state.own_player_over())
                }
                SessionEvent::Failed(error) => {
                    state.status = PlayerStatus::Stopped;
                    Then::GiveUp(state.own_player_over(), error)
                }
            }
        };
        match then {
            Then::Nothing => {}
            Then::Tell => self.emit_player(),
            Then::TellPosition(position) => self.emit(Event::Position(position)),
            Then::MoveOn(own_player) => {
                let_go(own_player).await;
                // Someone may have chosen something else meanwhile, which
                // `track_ended` looks at.
                if let Some(begun) = self.track_ended(generation) {
                    // A failure has already been reported by `finish_load`.
                    let _ = self.finish_load(begun).await;
                }
                if self.lock().status == PlayerStatus::Stopped {
                    self.emit_player();
                }
            }
            // As when the engine fails: playback stops, and does not go
            // on to a next track that may well fail too.
            Then::GiveUp(own_player, error) => {
                self.emit_player();
                self.emit_error(error.to_string());
                let_go(own_player).await;
            }
        }
        if let Some((session, place)) = resume
            && let Err(error) = session.command(SessionCommand::Seek(place)).await
        {
            tracing::debug!(%error, "the provider's player did not go on from where the track was left");
        }
        if playing {
            self.track_started();
            self.look_again_for_what_was_missing();
        }
    }

    /// Asks again what playback needs if something was missing when that
    /// was last asked. The program a provider plays in may have been
    /// started since, and it is playing: nobody should have to say so.
    fn look_again_for_what_was_missing(&self) {
        let missing = self
            .lock()
            .requirements
            .iter()
            .flatten()
            .any(|requirement| !requirement.is_met());
        if missing {
            let app = self.clone();
            tokio::spawn(async move { app.check_requirements().await });
        }
    }

    /// Sends a transport command to what the current track plays in: its
    /// provider's own player, or the engine.
    ///
    /// While the track is still on its way neither has it, and a Play or
    /// a Pause is kept for when it is there ([`State::to_play`]) and
    /// shown at once. A seek has nothing to seek in then, and fails as
    /// it does with nothing loaded. While the engine buffers it is told,
    /// and what was asked for is shown at once too, since it may say
    /// nothing of it: with "loading" left on show, the press after a pause
    /// would be another pause, and nothing would play on.
    async fn steer(&self, command: SessionCommand) -> Result<(), CoreError> {
        /// Who a command is for.
        enum For {
            Session(Arc<dyn PlayerSession>),
            Engine,
            /// Whatever the track on its way will play in.
            Later,
        }
        let (whom, changed) = {
            let mut state = self.lock();
            let wish = match command {
                SessionCommand::Play => Some(true),
                SessionCommand::Pause => Some(false),
                _ => None,
            };
            // Nothing is set playing once azmusic is closing. A pause is
            // still taken: the engine plays on until it goes.
            if state.closing && wish == Some(true) {
                return Ok(());
            }
            if let Some(play) = wish {
                state.to_play = play;
            }
            // There is nowhere in a broadcast to seek to. Not an error:
            // a media key or a lyrics line may ask without knowing.
            if state.live && matches!(command, SessionCommand::Seek(_)) {
                return Ok(());
            }
            // The place the user picks is the place to be, wherever the
            // track was going on from.
            if matches!(command, SessionCommand::Seek(_)) {
                state.sought();
            }
            let whom = if let Some(own) = &state.own_player {
                For::Session(own.session.clone())
            } else if wish.is_some() && state.awaiting() {
                For::Later
            } else {
                For::Engine
            };
            let shown = match whom {
                For::Later => state.waiting_status(),
                For::Engine if wish.is_some() && state.buffering => state.waiting_status(),
                _ => state.status,
            };
            let changed = state.status != shown;
            state.status = shown;
            (whom, changed)
        };
        if changed {
            self.emit_player();
        }
        match whom {
            For::Session(session) => return Ok(session.command(command).await?),
            For::Later => return Ok(()),
            For::Engine => {}
        }
        match command {
            SessionCommand::Play => self.engine.play()?,
            SessionCommand::Pause => self.engine.pause()?,
            SessionCommand::Stop => self.engine.stop()?,
            SessionCommand::Seek(position) => self.engine.seek(position)?,
            SessionCommand::SetVolume(volume) => self.engine.set_volume(volume)?,
        }
        Ok(())
    }

    /// Silences a provider's own player before azmusic exits, and gives
    /// up a song that is being saved. The engine goes with the
    /// application; a player outside it would play on, and so would a
    /// program a provider runs to fetch a song.
    ///
    /// From here on the core begins nothing that plays
    /// ([`State::closing`]): the task that listens to the engine runs on
    /// while the rest of azmusic closes, and a track that ended in that
    /// time would otherwise start the player just silenced, or ask a
    /// source whose program has been ended, which starts it again. What
    /// was asked of a source before this is dropped when it answers, as
    /// for any load that is no longer the last.
    pub async fn shut_down(&self) {
        let own_player = {
            let mut state = self.lock();
            // Where the listener got to is told while the sources can
            // still be: their programs are ended after this.
            state.leave();
            state.closing = true;
            state.load_generation += 1;
            state.own_player_over()
        };
        tokio::join!(self.last_places(), let_go(own_player));
        self.end_saves().await;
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
            // Nothing follows once azmusic is closing, and no task is
            // started to find it.
            if state.closing {
                return;
            }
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
                // The wait may have begun before azmusic did to close.
                if state.ahead_generation != generation || state.closing {
                    return;
                }
                state.ahead_settled = generation;
                // Nothing follows a broadcast until the user says so, and
                // then its stream is asked for as any track's is.
                if state.status == PlayerStatus::Stopped || state.live {
                    return;
                }
                state
                    .queue
                    .upcoming()
                    .filter(|track| {
                        !app.plays_by_itself(track) && !state.streams.has(&track.id, track.duration)
                    })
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

    /// How the user wants tracks played, and what the provider may want
    /// to know of this one.
    fn resolve_options(&self, track: &Track) -> ResolveOptions {
        let state = self.lock();
        ResolveOptions {
            quality: state.settings.playback.audio_quality,
            as_account: state.settings.playback.signed_in_streams,
            length: track.duration,
            ..ResolveOptions::default()
        }
    }

    async fn resolve(&self, track: &Track) -> Result<StreamDescriptor, CoreError> {
        // A saved track plays from its file, and its provider is asked
        // nothing.
        if let Some(stream) = self.saved_stream(track).await {
            return Ok(stream);
        }
        let provider = self.provider(track.id.provider())?;
        // Only a track whose saved file has just been found gone gets
        // here with such a provider. Asking it is playing, so that waits
        // until it is the track's turn (`finish_load`).
        if provider.capabilities().has(Capability::OwnPlayer) {
            return Err(ProviderError::Other("the saved file of this song has gone".into()).into());
        }
        let options = self.resolve_options(track);
        tracing::debug!(
            track = %track.id,
            quality = ?options.quality,
            as_account = options.as_account,
            "asking for the stream"
        );
        match provider.playback(&track.id, &options).await? {
            Playback::Stream(stream) => Ok(stream),
            Playback::Session(_) => Err(CoreError::UnexpectedPlayer(track.id.provider().clone())),
        }
    }

    async fn remove_from_queue(&self, index: usize) -> Result<(), CoreError> {
        /// What removing a track means for playback.
        enum After {
            /// Another track, or none, was removed: carry on.
            Nothing,
            /// The current track went and the next slid into its place,
            /// where its load has begun.
            LoadNext,
            /// The current track went and it was the last. With the
            /// provider's own player, if it was playing in one, and the
            /// number the stop was given ([`State::load_generation`]).
            Stop(Option<Arc<dyn PlayerSession>>, u64),
        }
        let mut begun = None;
        let after = {
            let mut state = self.lock();
            let was_current = state.queue.current_index() == Some(index);
            if state.queue.remove(index).is_none() {
                return Ok(());
            }
            if state.queue.is_empty() {
                // As when it is cleared: what is being found to follow the
                // track is not wanted any more.
                state.queue_epoch += 1;
            }
            if !was_current || state.status == PlayerStatus::Stopped {
                After::Nothing
            } else if index < state.queue.len()
                // A queue that repeats goes on with its first.
                || (state.queue.repeat() == RepeatMode::All && state.queue.skip_next().is_some())
            {
                // In the same breath as the track went: its end, heard
                // of now, is not the end of the one in its place.
                let play = state.status != PlayerStatus::Paused;
                begun = state.begin_load(play);
                After::LoadNext
            } else {
                state.load_generation += 1;
                state.status = PlayerStatus::Stopped;
                state.engine_unloaded();
                After::Stop(state.own_player_over(), state.load_generation)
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
            After::LoadNext => self.load(begun).await,
            After::Stop(own_player, generation) => {
                self.emit_player();
                let_go(own_player).await;
                Ok(self.silence(generation)?)
            }
        }
    }

    /// Plays `track` and fills the queue behind it with tracks like it.
    async fn start_radio(&self, track: Track) -> Result<(), CoreError> {
        let begun = self.move_and_begin(|state| {
            state.queue.replace(vec![track], 0);
            state.queue_epoch += 1;
            Some(true)
        });
        // Asked for outright, so it does not depend on autoplay being on.
        self.request_extension(true, Then::Nothing);
        self.load(begun).await
    }

    async fn open_link(&self, link: &str) -> Result<(), CoreError> {
        let target = self
            .providers
            .values()
            .find_map(|provider| provider.link_target(link))
            .ok_or(CoreError::UnknownLink)?;
        match target {
            LinkTarget::Track(id) => {
                // To be played, which nothing is once azmusic is closing:
                // its source is not asked about it either.
                if self.lock().closing {
                    return Ok(());
                }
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
    /// is set or autoplay is on and the queue is not repeating. With more
    /// tracks now on their way it returns the last load as it is then
    /// ([`State::load_generation`]), which a wait for them is one of.
    ///
    /// The fetch runs in its own task, so neither playback nor the audio
    /// event listener waits for the service.
    fn request_extension(&self, force: bool, then: Then) -> Option<u64> {
        let (seed, epoch, generation) = {
            let mut state = self.lock();
            let state = &mut *state;
            // No source is asked what to play next once azmusic closes.
            if state.closing {
                return None;
            }
            if matches!(then, Then::AdvanceAndWait(ended) if ended != state.load_generation) {
                return None;
            }
            let cursor = state.queue.current_index()?;
            let fetching = matches!(
                state.extension,
                Extension::Fetching { epoch, .. } if epoch == state.queue_epoch
            );
            if !fetching {
                let wanted = force
                    || (state.settings.playback.autoplay
                        && state.queue.repeat() == RepeatMode::Off);
                let seed = state.queue.tracks().last()?;
                let offered = self
                    .providers
                    .get(seed.id.provider())
                    .is_some_and(|provider| provider.capabilities().has(Capability::Radio));
                if !wanted || !offered || cursor + 1 != state.queue.len() {
                    return None;
                }
                // The fetch needs a runtime to run on.
                if tokio::runtime::Handle::try_current().is_err() {
                    return None;
                }
                state.extension = Extension::Fetching {
                    epoch: state.queue_epoch,
                    advance: None,
                    waiting: None,
                };
            }
            let shown_while_waiting = state.waiting_status();
            if let Extension::Fetching {
                advance, waiting, ..
            } = &mut state.extension
            {
                // The last wish counts: one from before a stop or another
                // load is as good as none.
                match then {
                    Then::Nothing => {}
                    Then::Advance => *advance = Some(state.load_generation),
                    Then::AdvanceAndWait(_) => {
                        state.load_generation += 1;
                        state.status = shown_while_waiting;
                        *waiting = Some(state.load_generation);
                        *advance = Some(state.load_generation);
                    }
                }
            }
            if fetching {
                return Some(state.load_generation);
            }
            let seed = state.queue.tracks().last().cloned()?;
            (seed, state.queue_epoch, state.load_generation)
        };
        let app = self.clone();
        tokio::spawn(async move { app.extend_queue(seed, epoch).await });
        Some(generation)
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

        let (added, begun, gave_up) = {
            let mut state = self.lock();
            let state = &mut *state;
            let Extension::Fetching {
                epoch: fetching,
                advance,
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

            // A stop, or a track loaded since, takes the wish to move on
            // back: what arrives is then only added.
            let still_wanted = advance == Some(state.load_generation);
            // With nothing found there may be a track all the same: one
            // the user added meanwhile.
            let advance = still_wanted && state.queue.skip_next().is_some();
            // Playback stopped to wait for this, and nothing came.
            let gave_up = !advance && waiting == Some(state.load_generation);
            if gave_up {
                state.status = PlayerStatus::Stopped;
            }
            // In the same breath as the move, and to wait paused if
            // that is how things stand: a pause may have come meanwhile.
            let play = state.status != PlayerStatus::Paused;
            let begun = advance.then(|| state.begin_load(play)).flatten();
            (added, begun, gave_up)
        };

        if let Err(error) = &fetched {
            tracing::warn!(seed = %seed.id, %error, "could not find tracks to play next");
        }
        if added > 0 || begun.is_some() {
            self.emit(Event::QueueChanged);
            self.emit_player();
        }
        if let Some(begun) = begun {
            self.load_begun(&begun);
            // A failure has already been reported by `finish_load`.
            let _ = self.finish_load(begun).await;
        } else if added > 0 {
            self.prepare_next();
        } else if gave_up {
            self.emit_player();
            if let Err(error) = &fetched {
                self.emit_error(format!("could not find more to play: {error}"));
            }
        }
    }

    /// A provider to ask something of. One the user has yet to agree to
    /// is asked nothing, so it is not to be had here; `known` is for what
    /// a provider says of itself.
    fn provider(&self, id: &ProviderId) -> Result<&Arc<dyn Provider>, CoreError> {
        let provider = self.known(id)?;
        let agreed = self.lock().settings.sources.agreed.clone();
        if self.held_back(id, &agreed) {
            return Err(CoreError::NotAgreed(provider.display_name().to_owned()));
        }
        Ok(provider)
    }

    /// A registered provider, for what it answers without being asked
    /// anything: its name, what it can do.
    fn known(&self, id: &ProviderId) -> Result<&Arc<dyn Provider>, CoreError> {
        self.providers
            .get(id)
            .ok_or_else(|| CoreError::UnknownProvider(id.clone()))
    }

    /// The engine's turn: see `engine_turn`. The state must not be held.
    fn engine_turn(&self) -> MutexGuard<'_, ()> {
        self.engine_turn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock is gone on with: a player that stops answering
        // is worse than one a step out of date. State is plain data, so
        // the worst a panic between two assignments of one update leaves
        // is one of them behind the other (a queue replaced, its epoch
        // not yet counted).
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot_of(&self, state: &State) -> PlayerSnapshot {
        // With nothing loaded there is no track, and so no position in it
        // and no length of it, whatever the last one left behind.
        let stopped = state.status == PlayerStatus::Stopped;
        let track = state.queue.current().filter(|_| !stopped);
        // Said from the moment it is to play, not once the player is
        // there: between two of its tracks nothing changes for a listener.
        // And for as long as the player has the track: one that is saved
        // while it plays there goes on playing there.
        let own_player = state.unloaded
            && track.is_some_and(|track| state.own_player.is_some() || self.plays_by_itself(track));
        let live = state.live && !stopped;
        PlayerSnapshot {
            status: state.status,
            track: track.cloned(),
            position: if stopped {
                Duration::ZERO
            } else {
                state.position
            },
            duration: if stopped || live {
                None
            } else {
                state.duration
            },
            volume: state.volume,
            speed: if own_player || live { 1.0 } else { state.speed },
            own_player,
            live,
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
        self.events.send(event);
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
mod tests;
