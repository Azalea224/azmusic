// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! MPRIS: the desktop's media keys, lock-screen and panel controls.
//!
//! [MPRIS] is the D-Bus interface Linux desktops use to show and control
//! whatever is playing. [`run`] offers it on the session bus as
//! `org.mpris.MediaPlayer2.azmusic` for as long as it is awaited.
//!
//! Like every integration this is a client of the App API and nothing more:
//! what the desktop asks for becomes a [`Command`], and what it is shown is
//! worked out from the core's [`PlayerSnapshot`]. The working-out is plain
//! functions with tests; only [`run`] and [`Service`] need a session bus.
//!
//! `OpenUri` takes the links a second launch does ([`crate::deep_link`]).
//! Not offered: the optional track list and playlists interfaces.
//!
//! [MPRIS]: https://specifications.freedesktop.org/mpris-spec/latest/

use std::time::{Duration, Instant};

use azmusic_core::{App, Capability, Command, Event, PlayerSnapshot, PlayerStatus, RepeatMode};
use mpris_server::zbus::{self, fdo};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property, RootInterface,
    Server, Signal, Time, TrackId, Volume,
};
use tokio::runtime::Handle;

use crate::{deep_link, single_instance};
use tokio::sync::broadcast::error::RecvError;

/// The last part of the bus name, `org.mpris.MediaPlayer2.azmusic`.
pub const BUS_NAME_SUFFIX: &str = "azmusic";

/// The slowest and fastest playback the core accepts.
const RATE_RANGE: (PlaybackRate, PlaybackRate) = (0.25, 4.0);

/// How far a reported position may be from where steady playback would have
/// put it before the desktop is told the position jumped. Positions arrive
/// about twice a second, so this is a few reports' worth of slack.
const JUMP_TOLERANCE: Duration = Duration::from_millis(1500);

/// The cover size asked for. Desktops show it at most this large.
const ART_SIZE_PX: u32 = 512;

/// Object paths for tracks start with this.
const TRACK_PATH_PREFIX: &str = "/io/github/azalea224/azmusic/track/";

/// What the application says about itself over MPRIS.
#[derive(Debug, Clone)]
pub struct MprisOptions {
    /// The name shown to the user, such as `azmusic`.
    pub identity: String,
    /// The desktop file's name without `.desktop`, from which the desktop
    /// takes the icon.
    pub desktop_entry: String,
}

/// MPRIS could not be offered.
#[derive(Debug, thiserror::Error)]
#[error("could not offer MPRIS on the session bus: {0}")]
pub struct MprisError(#[from] zbus::Error);

/// Offers MPRIS on the session bus and keeps it in step with the core until
/// the core goes away.
///
/// Call it from inside the Tokio runtime. It fails at once when there is no
/// session bus or another program already owns the name; the application
/// works without it, only the media keys do not.
pub async fn run(app: App, options: MprisOptions) -> Result<(), MprisError> {
    // Subscribed before the first snapshot, so nothing between the two is
    // missed.
    let mut events = app.subscribe();
    let service = Service {
        app: app.clone(),
        runtime: Handle::current(),
        options,
    };
    let server = Server::new(BUS_NAME_SUFFIX, service).await?;
    tracing::debug!(name = %server.bus_name(), "offering MPRIS");

    let first = app.snapshot();
    let mut shown = View::of(&first, more_follows(&app, &first));
    let mut clock = PositionClock::new(&first, Instant::now());

    loop {
        // What the core now says, or `None` when only the position moved.
        let snapshot = match events.recv().await {
            Ok(Event::Player(snapshot)) => Some(*snapshot),
            // The queue's length and cursor decide what Next can do, and
            // on the last track the autoplay setting does. After missed
            // events, start again from the truth.
            Ok(Event::QueueChanged | Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                Some(app.snapshot())
            }
            Ok(Event::Position(position)) => {
                if clock.observe(position, Instant::now()) {
                    seeked(&server, position).await;
                }
                None
            }
            // Not for the desktop's player controls.
            Ok(_) => None,
            Err(RecvError::Closed) => return Ok(()),
        };
        let Some(snapshot) = snapshot else {
            continue;
        };

        let view = View::of(&snapshot, more_follows(&app, &snapshot));
        let changes = view.changes_since(&shown);
        let new_track = view.metadata.trackid() != shown.metadata.trackid();
        shown = view;
        if !changes.is_empty()
            && let Err(error) = server.properties_changed(changes).await
        {
            tracing::warn!(%error, "could not tell the desktop what changed");
        }

        let now = Instant::now();
        let jumped = clock.observe(snapshot.position, now);
        clock.follow(&snapshot, now);
        // A new track starts its own timeline, which desktops only pick up
        // from this signal.
        if jumped || new_track {
            clock.told(snapshot.position);
            seeked(&server, snapshot.position).await;
        }
    }
}

/// Tells the desktop the position is not where it would work it out to be.
async fn seeked(server: &Server<Service>, position: Duration) {
    let signal = Signal::Seeked {
        position: time(position),
    };
    if let Err(error) = server.emit(signal).await {
        tracing::warn!(%error, "could not tell the desktop about a seek");
    }
}

/// Whether Next on the queue's last track goes on to another, because the
/// core then fetches tracks like it: autoplay is on, the queue does not
/// repeat, and the track's service says what goes with it.
fn more_follows(app: &App, snapshot: &PlayerSnapshot) -> bool {
    let on_last = snapshot
        .queue_index
        .is_some_and(|index| index + 1 == snapshot.queue_len);
    if !on_last || snapshot.repeat != RepeatMode::Off || !app.settings().playback.autoplay {
        return false;
    }
    // Stopped, the queue has a current track all the same, which the
    // snapshot does not name.
    let last = snapshot
        .track
        .clone()
        .or_else(|| app.queue().last().cloned());
    last.is_some_and(|track| app.can(track.id.provider(), Capability::Radio))
}

/// Everything MPRIS shows that can change, worked out from one snapshot.
#[derive(Debug, Clone, PartialEq)]
struct View {
    playback_status: PlaybackStatus,
    loop_status: LoopStatus,
    shuffle: bool,
    rate: PlaybackRate,
    metadata: Metadata,
    volume: Volume,
    can_go_next: bool,
    can_go_previous: bool,
    can_play: bool,
    can_pause: bool,
    can_seek: bool,
}

impl View {
    /// `more_follows` is whether there is something after the last track:
    /// [`more_follows`].
    fn of(snapshot: &PlayerSnapshot, more_follows: bool) -> Self {
        let has_track = snapshot.track.is_some();
        let has_queue = snapshot.queue_len > 0;
        // A queue that was only added to has no current track yet, and Next
        // starts it.
        let at_end = snapshot
            .queue_index
            .is_some_and(|index| index + 1 >= snapshot.queue_len);
        Self {
            playback_status: match snapshot.status {
                // MPRIS has no word for "about to play".
                PlayerStatus::Playing | PlayerStatus::Loading => PlaybackStatus::Playing,
                PlayerStatus::Paused => PlaybackStatus::Paused,
                PlayerStatus::Stopped => PlaybackStatus::Stopped,
            },
            loop_status: loop_status(snapshot.repeat),
            shuffle: snapshot.shuffle,
            rate: f64::from(snapshot.speed),
            metadata: metadata(snapshot),
            volume: f64::from(snapshot.volume),
            can_go_next: has_queue
                && (!at_end || snapshot.repeat != RepeatMode::Off || more_follows),
            // Previous restarts the track when there is nothing before it.
            can_go_previous: has_queue,
            can_play: has_queue,
            can_pause: has_track,
            // There is nowhere in a broadcast to seek to.
            can_seek: has_track && !snapshot.live,
        }
    }

    /// The properties whose value differs from `old`, to announce.
    fn changes_since(&self, old: &Self) -> Vec<Property> {
        let mut changes = Vec::new();
        if self.playback_status != old.playback_status {
            changes.push(Property::PlaybackStatus(self.playback_status));
        }
        if self.loop_status != old.loop_status {
            changes.push(Property::LoopStatus(self.loop_status));
        }
        if self.shuffle != old.shuffle {
            changes.push(Property::Shuffle(self.shuffle));
        }
        if self.rate != old.rate {
            changes.push(Property::Rate(self.rate));
        }
        if self.metadata != old.metadata {
            changes.push(Property::Metadata(self.metadata.clone()));
        }
        if self.volume != old.volume {
            changes.push(Property::Volume(self.volume));
        }
        if self.can_go_next != old.can_go_next {
            changes.push(Property::CanGoNext(self.can_go_next));
        }
        if self.can_go_previous != old.can_go_previous {
            changes.push(Property::CanGoPrevious(self.can_go_previous));
        }
        if self.can_play != old.can_play {
            changes.push(Property::CanPlay(self.can_play));
        }
        if self.can_pause != old.can_pause {
            changes.push(Property::CanPause(self.can_pause));
        }
        if self.can_seek != old.can_seek {
            changes.push(Property::CanSeek(self.can_seek));
        }
        changes
    }
}

fn loop_status(repeat: RepeatMode) -> LoopStatus {
    match repeat {
        RepeatMode::Off => LoopStatus::None,
        RepeatMode::One => LoopStatus::Track,
        RepeatMode::All => LoopStatus::Playlist,
    }
}

fn repeat_mode(loop_status: LoopStatus) -> RepeatMode {
    match loop_status {
        LoopStatus::None => RepeatMode::Off,
        LoopStatus::Track => RepeatMode::One,
        LoopStatus::Playlist => RepeatMode::All,
    }
}

/// The current track as MPRIS metadata; empty when nothing is loaded.
fn metadata(snapshot: &PlayerSnapshot) -> Metadata {
    let Some(track) = &snapshot.track else {
        return Metadata::new();
    };
    let mut metadata = Metadata::builder()
        .trackid(track_id(&track.id))
        .title(track.title.as_str())
        .artist(track.artists.iter().map(|artist| artist.name.as_str()));
    if let Some(album) = &track.album {
        metadata = metadata.album(album.title.as_str());
    }
    // What the engine measured, or what the catalogue says until then.
    // A broadcast has none, whatever either says.
    if let Some(length) = length_of(snapshot, track) {
        metadata = metadata.length(time(length));
    }
    if let Some(art) = track.artwork.best_for(ART_SIZE_PX) {
        metadata = metadata.art_url(art.url.as_str());
    }
    metadata.build()
}

/// How long the current track is, as far as is known. A broadcast has no
/// length.
fn length_of(snapshot: &PlayerSnapshot, track: &azmusic_model::Track) -> Option<Duration> {
    if snapshot.live {
        return None;
    }
    snapshot.duration.or(track.duration)
}

/// The D-Bus object path that stands for a track.
///
/// Path elements may only hold ASCII letters, digits and `_`, so every other
/// byte of the id is written as `_` and two hex digits, `_` itself included.
fn track_path(id: &azmusic_model::TrackId) -> String {
    use std::fmt::Write as _;

    let mut path = String::from(TRACK_PATH_PREFIX);
    for byte in id.to_string().bytes() {
        if byte.is_ascii_alphanumeric() {
            path.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(path, "_{byte:02x}");
        }
    }
    path
}

fn track_id(id: &azmusic_model::TrackId) -> TrackId {
    // `track_path` only produces valid object paths; the fallback is for
    // the type's sake.
    TrackId::try_from(track_path(id)).unwrap_or(TrackId::NO_TRACK)
}

fn time(duration: Duration) -> Time {
    Time::from_micros(i64::try_from(duration.as_micros()).unwrap_or(i64::MAX))
}

/// What a relative seek comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeekTarget {
    /// Go to this position in the current track.
    Position(Duration),
    /// Past the end, which MPRIS defines as skipping to the next track.
    Next,
}

/// Where seeking by `offset_micros` from `position` lands. Before the start
/// means the start.
fn seek_target(position: Duration, length: Option<Duration>, offset_micros: i64) -> SeekTarget {
    let from = i64::try_from(position.as_micros()).unwrap_or(i64::MAX);
    let to = Duration::from_micros(u64::try_from(from.saturating_add(offset_micros)).unwrap_or(0));
    match length {
        Some(length) if to > length => SeekTarget::Next,
        _ => SeekTarget::Position(to),
    }
}

/// Works out where the desktop takes playback to have got to, so that a
/// position somewhere else can be recognised and told.
///
/// A desktop counts on by itself from what it was last told, for as long
/// as it is told that music plays. That is so while a track is being
/// fetched as well, when the position stands still: MPRIS has no word for
/// it but `Playing`.
#[derive(Debug)]
struct PositionClock {
    position: Duration,
    at: Instant,
    /// Whether the desktop was told that music plays.
    playing: bool,
    rate: f64,
}

/// Whether MPRIS says of this state that music plays.
fn is_playing(status: PlayerStatus) -> bool {
    matches!(status, PlayerStatus::Playing | PlayerStatus::Loading)
}

impl PositionClock {
    fn new(snapshot: &PlayerSnapshot, now: Instant) -> Self {
        Self {
            position: snapshot.position,
            at: now,
            playing: is_playing(snapshot.status),
            rate: f64::from(snapshot.speed),
        }
    }

    /// Takes in a reported position. True when it is not where the desktop
    /// takes it to be, which the desktop is then to be told.
    fn observe(&mut self, position: Duration, now: Instant) -> bool {
        let expected = if self.playing {
            let elapsed = now.saturating_duration_since(self.at);
            self.position + elapsed.mul_f64(self.rate.max(0.0))
        } else {
            self.position
        };
        let jumped = position.abs_diff(expected) > JUMP_TOLERANCE;
        // A desktop that is told nothing goes on from where it was, and
        // small differences add up there.
        self.position = if jumped { position } else { expected };
        self.at = now;
        jumped
    }

    /// The desktop is told this position, whether or not it had jumped.
    fn told(&mut self, position: Duration) {
        self.position = position;
    }

    /// Takes on the snapshot's transport state. Call after [`Self::observe`].
    fn follow(&mut self, snapshot: &PlayerSnapshot, now: Instant) {
        self.playing = is_playing(snapshot.status);
        self.rate = f64::from(snapshot.speed);
        self.at = now;
    }
}

/// Answers the desktop's questions and passes its requests to the core.
#[derive(Debug)]
struct Service {
    app: App,
    runtime: Handle,
    options: MprisOptions,
}

impl Service {
    /// Sends a command without making the desktop wait for it: starting a
    /// track takes seconds, and a D-Bus caller gives up before long.
    fn send(&self, command: Command) {
        let app = self.app.clone();
        self.runtime.spawn(async move {
            // A track that cannot be loaded reaches the window as an
            // `Event::Error` from the core, so this is only logged.
            if let Err(error) = app.dispatch(command).await {
                tracing::warn!(%error, "a command from MPRIS failed");
            }
        });
    }

    fn view(&self) -> View {
        let snapshot = self.app.snapshot();
        View::of(&snapshot, more_follows(&self.app, &snapshot))
    }
}

impl RootInterface for Service {
    async fn raise(&self) -> fdo::Result<()> {
        // MPRIS has no way to pass an activation token on.
        self.send(Command::ShowWindow(None));
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        self.send(Command::Quit);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> zbus::Result<()> {
        Err(fdo::Error::NotSupported("azmusic has no fullscreen mode".into()).into())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok(self.options.identity.clone())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok(self.options.desktop_entry.clone())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(deep_link::SCHEMES
            .iter()
            .chain(&["https"])
            .map(|scheme| (*scheme).to_owned())
            .collect())
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(Vec::new())
    }
}

impl PlayerInterface for Service {
    async fn next(&self) -> fdo::Result<()> {
        self.send(Command::Next);
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.send(Command::Previous);
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        // Pausing with nothing loaded is an error to the engine and nothing
        // at all to MPRIS.
        if self.app.snapshot().track.is_some() {
            self.send(Command::Pause);
        }
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.send(Command::TogglePlayPause);
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.send(Command::Stop);
        Ok(())
    }

    async fn play(&self) -> fdo::Result<()> {
        match self.app.snapshot().status {
            PlayerStatus::Paused => self.send(Command::Play),
            // Starts the queue where it stands, if there is one.
            PlayerStatus::Stopped => self.send(Command::TogglePlayPause),
            PlayerStatus::Playing | PlayerStatus::Loading => {}
        }
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        let snapshot = self.app.snapshot();
        let Some(track) = &snapshot.track else {
            return Ok(());
        };
        // `CanSeek` is false for a broadcast, and such a request is then
        // to be ignored.
        if snapshot.live {
            return Ok(());
        }
        let length = length_of(&snapshot, track);
        match seek_target(snapshot.position, length, offset.as_micros()) {
            SeekTarget::Position(position) => self.send(Command::Seek(position)),
            SeekTarget::Next => self.send(Command::Next),
        }
        Ok(())
    }

    async fn set_position(&self, track_id: TrackId, position: Time) -> fdo::Result<()> {
        let snapshot = self.app.snapshot();
        let Some(track) = &snapshot.track else {
            return Ok(());
        };
        // The spec says to ignore a request for a track that has since
        // changed, and a position outside the track.
        let Ok(micros) = u64::try_from(position.as_micros()) else {
            return Ok(());
        };
        let position = Duration::from_micros(micros);
        if snapshot.live {
            return Ok(());
        }
        let length = length_of(&snapshot, track);
        if track_id == self::track_id(&track.id) && length.is_none_or(|length| position <= length) {
            self.send(Command::Seek(position));
        }
        Ok(())
    }

    async fn open_uri(&self, uri: String) -> fdo::Result<()> {
        let link = deep_link::parse(&uri)
            .ok_or_else(|| fdo::Error::InvalidArgs("this is not a link azmusic can open".into()))?;
        // Opening takes seconds; whether it worked is shown in the window.
        single_instance::open_link(&self.app, link);
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        Ok(self.view().playback_status)
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        Ok(self.view().loop_status)
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> zbus::Result<()> {
        self.send(Command::SetRepeat(repeat_mode(loop_status)));
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(self.view().rate)
    }

    async fn set_rate(&self, rate: PlaybackRate) -> zbus::Result<()> {
        if rate == 0.0 {
            // The spec's way of asking for a pause.
            self.send(Command::Pause);
        } else if rate.is_finite() {
            // Narrowing is fine: the value is clamped to the range first.
            #[allow(clippy::cast_possible_truncation)]
            let speed = rate.clamp(RATE_RANGE.0, RATE_RANGE.1) as f32;
            self.send(Command::SetSpeed(speed));
        }
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        Ok(self.view().shuffle)
    }

    async fn set_shuffle(&self, shuffle: bool) -> zbus::Result<()> {
        self.send(Command::SetShuffle(shuffle));
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        Ok(self.view().metadata)
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        Ok(self.view().volume)
    }

    async fn set_volume(&self, volume: Volume) -> zbus::Result<()> {
        if volume.is_finite() {
            // Narrowing is fine: the value is clamped to 0..=1 first.
            #[allow(clippy::cast_possible_truncation)]
            let volume = volume.clamp(0.0, 1.0) as f32;
            self.send(Command::SetVolume(volume));
        }
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        Ok(time(self.app.snapshot().position))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(RATE_RANGE.0)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(RATE_RANGE.1)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(self.view().can_go_next)
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(self.view().can_go_previous)
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(self.view().can_play)
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(self.view().can_pause)
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(self.view().can_seek)
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use azmusic_audio::NullEngine;
    use azmusic_model::{AlbumRef, ArtistRef, Artwork, LikeStatus, Thumbnail, Track};
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.parse().expect("valid id"),
            title: "Lantern Light".into(),
            artists: vec![
                ArtistRef {
                    id: None,
                    name: "Mira Vale".into(),
                },
                ArtistRef {
                    id: None,
                    name: "The Understudies".into(),
                },
            ],
            album: Some(AlbumRef {
                id: None,
                title: "Harbour".into(),
            }),
            duration: Some(Duration::from_secs(200)),
            artwork: Artwork(vec![
                Thumbnail {
                    url: "https://img.example/60".into(),
                    width: Some(60),
                    height: Some(60),
                },
                Thumbnail {
                    url: "https://img.example/544".into(),
                    width: Some(544),
                    height: Some(544),
                },
            ]),
            explicit: false,
            like: LikeStatus::Indifferent,
        }
    }

    /// The first of three queued tracks, playing.
    fn playing() -> PlayerSnapshot {
        PlayerSnapshot {
            status: PlayerStatus::Playing,
            track: Some(track("ytmusic:Jb6gcoR266U")),
            position: Duration::from_secs(10),
            duration: None,
            volume: 1.0,
            speed: 1.0,
            own_player: false,
            live: false,
            queue_index: Some(0),
            queue_len: 3,
            repeat: RepeatMode::Off,
            shuffle: false,
        }
    }

    #[test]
    fn nothing_loaded_offers_nothing() {
        let view = View::of(&PlayerSnapshot::default(), false);
        assert_eq!(view.playback_status, PlaybackStatus::Stopped);
        assert_eq!(view.metadata, Metadata::new());
        assert!(!view.can_play && !view.can_pause && !view.can_seek);
        assert!(!view.can_go_next && !view.can_go_previous);
    }

    #[test]
    fn a_queue_that_was_only_added_to_can_be_started() {
        let snapshot = PlayerSnapshot {
            queue_len: 1,
            ..PlayerSnapshot::default()
        };
        let view = View::of(&snapshot, false);
        assert!(view.can_play && view.can_go_next);
        assert!(!view.can_pause);
    }

    #[test]
    fn a_playing_track_is_described() {
        let view = View::of(&playing(), false);
        assert_eq!(view.playback_status, PlaybackStatus::Playing);
        assert_eq!(view.loop_status, LoopStatus::None);
        assert!(view.can_play && view.can_pause && view.can_seek);
        assert!(view.can_go_next && view.can_go_previous);

        let metadata = &view.metadata;
        assert_eq!(metadata.title(), Some("Lantern Light"));
        assert_eq!(
            metadata.artist(),
            Some(vec!["Mira Vale".to_owned(), "The Understudies".to_owned()])
        );
        assert_eq!(metadata.album(), Some("Harbour"));
        assert_eq!(metadata.length(), Some(Time::from_secs(200)));
        assert_eq!(
            metadata.art_url().as_deref(),
            Some("https://img.example/544")
        );
        assert_eq!(
            metadata.trackid().map(|id| id.to_string()),
            Some("/io/github/azalea224/azmusic/track/ytmusic_3aJb6gcoR266U".to_owned())
        );
    }

    #[test]
    fn loading_counts_as_playing_and_the_measured_length_wins() {
        let mut snapshot = playing();
        snapshot.status = PlayerStatus::Loading;
        snapshot.duration = Some(Duration::from_millis(201_500));
        let view = View::of(&snapshot, false);
        assert_eq!(view.playback_status, PlaybackStatus::Playing);
        assert_eq!(view.metadata.length(), Some(Time::from_millis(201_500)));
    }

    #[test]
    fn a_broadcast_has_no_length_and_nowhere_to_seek_to() {
        let mut snapshot = playing();
        snapshot.live = true;
        // Neither what an engine made of it nor what a catalogue said.
        snapshot.duration = Some(Duration::from_secs(7));
        let view = View::of(&snapshot, false);
        assert_eq!(view.playback_status, PlaybackStatus::Playing);
        assert!(view.can_play && view.can_pause);
        assert!(!view.can_seek);
        assert_eq!(view.metadata.length(), None);
        assert_eq!(view.metadata.title(), Some("Lantern Light"));

        // The change is told: a desktop greys out its seek bar by it.
        let before = View::of(&playing(), false);
        assert!(
            view.changes_since(&before)
                .iter()
                .any(|change| matches!(change, Property::CanSeek(false)))
        );
    }

    #[test]
    fn next_is_offered_only_when_there_is_somewhere_to_go() {
        let mut last = playing();
        last.queue_index = Some(2);
        assert!(!View::of(&last, false).can_go_next);
        // Previous still restarts the track.
        assert!(View::of(&last, false).can_go_previous);

        last.repeat = RepeatMode::All;
        assert!(View::of(&last, false).can_go_next);
        last.repeat = RepeatMode::One;
        assert!(View::of(&last, false).can_go_next);
    }

    #[tokio::test(start_paused = true)]
    async fn next_is_offered_on_the_last_track_while_autoplay_would_go_on() {
        // An application of its own, and no bus.
        let provider = FakeProvider::new();
        let mut tracks = provider.tracks()[..2].to_vec();
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let offered = || {
            let snapshot = app.snapshot();
            View::of(&snapshot, more_follows(&app, &snapshot)).can_go_next
        };
        assert!(!offered(), "there is no queue");
        let send = async |command| app.dispatch(command).await.expect("works");
        send(Command::SetAutoplay(false)).await;
        send(Command::PlayTracks {
            tracks: tracks.clone(),
            start: 0,
        })
        .await;
        assert!(offered(), "another track follows");
        send(Command::JumpTo(1)).await;
        assert!(!offered(), "it is the last, and nothing is fetched");
        send(Command::SetAutoplay(true)).await;
        assert_eq!(app.snapshot().queue_len, 2, "more is still to come");
        assert!(offered());
        // Stopped, Next goes on from there too.
        send(Command::Stop).await;
        assert_eq!(app.snapshot().track, None);
        assert_eq!(app.snapshot().queue_len, 2);
        assert!(offered());

        // A track of a service that says of nothing what goes with it.
        send(Command::SetAutoplay(false)).await;
        tracks[1].id = "elsewhere:x".parse().expect("a track id");
        send(Command::ClearQueue).await;
        send(Command::Enqueue(tracks)).await;
        let mut last = app.snapshot();
        last.queue_index = Some(1);
        send(Command::SetAutoplay(true)).await;
        assert!(!more_follows(&app, &last));
    }

    #[test]
    fn only_what_changed_is_announced() {
        let before = View::of(&playing(), false);
        assert!(before.changes_since(&before).is_empty());

        let mut snapshot = playing();
        snapshot.status = PlayerStatus::Paused;
        snapshot.volume = 0.5;
        let after = View::of(&snapshot, false);
        assert_eq!(
            after.changes_since(&before),
            [
                Property::PlaybackStatus(PlaybackStatus::Paused),
                Property::Volume(0.5),
            ]
        );

        // The position moving on is not a property change.
        let mut later = snapshot.clone();
        later.position = Duration::from_secs(60);
        assert!(View::of(&later, false).changes_since(&after).is_empty());

        let mut next = snapshot;
        next.track = Some(track("ytmusic:dQw4w9WgXcQ"));
        next.queue_index = Some(2);
        let changes = View::of(&next, false).changes_since(&after);
        assert!(matches!(
            changes.as_slice(),
            [Property::Metadata(_), Property::CanGoNext(false)]
        ));
    }

    #[test]
    fn repeat_modes_map_both_ways() {
        for repeat in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
            assert_eq!(repeat_mode(loop_status(repeat)), repeat);
        }
        assert_eq!(loop_status(RepeatMode::One), LoopStatus::Track);
        assert_eq!(loop_status(RepeatMode::All), LoopStatus::Playlist);
    }

    #[test]
    fn track_paths_are_valid_and_distinct() {
        let path = |id: &str| track_path(&id.parse().expect("valid id"));
        // `-` and `_` are both legal in video ids and must not collide.
        assert_eq!(
            path("ytmusic:a-b_c"),
            "/io/github/azalea224/azmusic/track/ytmusic_3aa_2db_5fc"
        );
        assert_ne!(path("ytmusic:a-b"), path("ytmusic:a_b"));
        for id in [
            "ytmusic:Jb6gcoR266U",
            "ytmusic:-_-_-_-_-_-",
            "fake:track 1/é",
        ] {
            assert!(
                TrackId::try_from(path(id)).is_ok(),
                "{id} gives an invalid path"
            );
        }
    }

    #[test]
    fn relative_seeks_stay_inside_the_track() {
        let at = Duration::from_secs(10);
        let length = Some(Duration::from_secs(200));
        let second = 1_000_000;
        assert_eq!(
            seek_target(at, length, 5 * second),
            SeekTarget::Position(Duration::from_secs(15))
        );
        assert_eq!(
            seek_target(at, length, -30 * second),
            SeekTarget::Position(Duration::ZERO)
        );
        assert_eq!(seek_target(at, length, 500 * second), SeekTarget::Next);
        // With no known length there is no end to pass.
        assert_eq!(
            seek_target(at, None, 500 * second),
            SeekTarget::Position(Duration::from_secs(510))
        );
        assert_eq!(
            seek_target(at, length, i64::MIN),
            SeekTarget::Position(Duration::ZERO)
        );
    }

    #[test]
    fn steady_playback_is_not_a_seek_and_a_jump_is() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut clock = PositionClock::new(&playing(), start);

        // Half a second later, half a second further on.
        assert!(!clock.observe(Duration::from_millis(10_500), after(500)));
        assert!(!clock.observe(Duration::from_millis(11_000), after(1_010)));
        // The user drags the slider.
        assert!(clock.observe(Duration::from_secs(90), after(1_500)));
        assert!(!clock.observe(Duration::from_millis(90_500), after(2_000)));
        // Backwards counts too.
        assert!(clock.observe(Duration::from_secs(5), after(2_500)));
    }

    #[test]
    fn a_pause_is_not_mistaken_for_a_seek() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut clock = PositionClock::new(&playing(), start);

        let mut paused = playing();
        paused.status = PlayerStatus::Paused;
        paused.position = Duration::from_secs(11);
        assert!(!clock.observe(paused.position, after(1)));
        clock.follow(&paused, after(1));

        // Ten minutes pass with nothing moving.
        let mut resumed = paused.clone();
        resumed.status = PlayerStatus::Playing;
        assert!(!clock.observe(resumed.position, after(601)));
        clock.follow(&resumed, after(601));
        assert!(!clock.observe(Duration::from_secs(12), after(602)));

        // Seeking while paused is still a seek.
        clock.follow(&paused, after(603));
        assert!(clock.observe(Duration::from_secs(100), after(604)));
    }

    /// Says that a snapshot was seen, as [`run`] does, and gives whether
    /// the desktop is to be told where playback is.
    fn seen(clock: &mut PositionClock, snapshot: &PlayerSnapshot, now: Instant) -> bool {
        let jumped = clock.observe(snapshot.position, now);
        clock.follow(snapshot, now);
        jumped
    }

    #[test]
    fn a_wait_for_the_music_is_told_once_it_plays() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        // The desktop hears "Playing" from the moment a song is to be
        // fetched, and counts on from there.
        let mut loading = playing();
        loading.status = PlayerStatus::Loading;
        loading.position = Duration::ZERO;
        let mut clock = PositionClock::new(&loading, start);
        let mut started = loading.clone();
        started.status = PlayerStatus::Playing;
        assert!(
            seen(&mut clock, &started, after(4_000)),
            "it is four seconds behind what the desktop shows"
        );
        assert!(!clock.observe(Duration::from_millis(500), after(4_500)));

        // The same where the wait comes to the desktop in small pieces,
        // each too short to be told by itself.
        let mut clock = PositionClock::new(&loading, start);
        let told = [1_000, 2_000, 3_000, 4_000]
            .map(|millis| seen(&mut clock, &loading, after(millis)))
            .into_iter()
            .filter(|told| *told)
            .count();
        assert_eq!(told, 2);

        // And where a song that plays runs dry for a while.
        let mut clock = PositionClock::new(&playing(), start);
        let mut dry = playing();
        dry.status = PlayerStatus::Loading;
        dry.position = Duration::from_secs(11);
        assert!(!seen(&mut clock, &dry, after(1_000)));
        dry.status = PlayerStatus::Playing;
        assert!(seen(&mut clock, &dry, after(9_000)));
    }

    #[test]
    fn speed_is_taken_into_account() {
        let start = Instant::now();
        let mut fast = playing();
        fast.speed = 2.0;
        let mut clock = PositionClock::new(&fast, start);
        // Two seconds of wall time is four seconds of music.
        assert!(!clock.observe(Duration::from_secs(14), start + Duration::from_secs(2)));
    }
}
