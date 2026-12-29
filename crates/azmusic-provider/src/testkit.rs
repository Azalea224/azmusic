// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A fake provider and the conformance suite.
//!
//! [`FakeProvider`] serves a small in-memory catalogue so the core and the UI
//! can be developed and tested with no network. [`check_conformance`] is the
//! set of rules every provider must follow; each provider crate runs it
//! against itself in its tests.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Category, CategoryId, Comment,
    Comments, Episode, Item, LikeStatus, Page, Playlist, PlaylistId, Podcast, PodcastId,
    ProviderId, SearchFilter, SearchQuery, SearchResults, SearchSuggestion, Shelf, Track, TrackId,
};
use azmusic_model::{LyricLine, Lyrics, LyricsBody};

use crate::{
    Account, AudioQuality, AuthState, Browser, Capabilities, Capability, Credentials, Imported,
    LibraryPart, LibrarySection, LinkTarget, Listened, Needed, NewPlaylist, Playback,
    PlayerSession, PlaylistPrivacy, Provider, ProviderError, Requirement, RequirementState,
    ResolveOptions, Result, SaveTarget, SavedFile, SessionCommand, SessionEvent, SignInMethod,
    StreamDescriptor, StreamResolver,
};

/// What the fake service knows about its one listener.
#[derive(Debug, Default)]
struct Listener {
    signed_in: bool,
    ratings: HashMap<TrackId, LikeStatus>,
    /// The listener's own playlists, the newest first.
    lists: Vec<OwnList>,
    /// How many playlists there have been, for the id of the next.
    lists_made: u32,
    /// The tracks the service was told were played, in the order it was
    /// told.
    played: Vec<TrackId>,
    /// Whether the listener follows the one podcast.
    follows: bool,
    /// How far into each episode the listener got.
    places: HashMap<TrackId, Duration>,
    /// The episodes the listener heard to their end.
    heard_out: HashSet<TrackId>,
    /// The places the service was told of, in the order it was told:
    /// the last [`MOST_REMEMBERED`] of them.
    noted: Vec<(TrackId, Listened)>,
    /// The tracks whose place was asked for, in the order it was asked:
    /// the last [`MOST_REMEMBERED`] of them.
    resumes_asked: Vec<TrackId>,
}

/// How much of what it was told the made-up service keeps for a test to
/// read. It also stands in for a service under `--demo`, for as long as
/// that plays.
const MOST_REMEMBERED: usize = 1024;

/// Adds to what is remembered, and lets go of the oldest half when that
/// is full.
fn remember<T>(kept: &mut Vec<T>, new: T) {
    if kept.len() >= MOST_REMEMBERED {
        kept.drain(..MOST_REMEMBERED / 2);
    }
    kept.push(new);
}

/// One of the listener's own playlists.
#[derive(Debug, Clone)]
struct OwnList {
    id: PlaylistId,
    title: String,
    description: String,
    privacy: PlaylistPrivacy,
    /// Its tracks, in order.
    tracks: Vec<TrackId>,
}

/// An in-memory provider with a handful of made-up tracks, the albums they
/// are on, the artists who made them, one playlist of the service's and
/// one of the listener's own, who can make more, and one podcast with its
/// episodes. Two of the tracks have made-up comments under them. Signing
/// in takes [`FakeProvider::SIGN_IN`]; the listener has uploaded two
/// songs, and follows the podcast once they said so
/// ([`Provider::set_subscribed`]). It keeps what it was told was played
/// ([`FakeProvider::played`]), and how far into each episode the listener
/// got ([`Provider::note_position`]): an episode goes on from where it
/// was left, a song never does.
///
/// Every track can be saved as a file ([`Provider::save`]): a quarter of
/// a second of silence and a small square for a cover, written at once
/// and without a network. [`FakeProvider::set_saves`] makes saving go
/// wrong in the ways a real one can, and
/// [`FakeProvider::with_save_notice`] gives it something to tell the user
/// first. [`FakeProvider::with_notice`] gives it something to agree to
/// before it is switched on at all, and
/// [`FakeProvider::with_pasted_link`] another way to sign in.
#[derive(Debug, Clone)]
pub struct FakeProvider {
    id: ProviderId,
    tracks: Vec<Track>,
    albums: Vec<Album>,
    artists: Vec<Artist>,
    playlist: Playlist,
    /// The one podcast, and its episodes, newest first.
    podcast: Podcast,
    episodes: Vec<Episode>,
    /// The songs the listener uploaded. They are in no search and on no
    /// album.
    uploads: Vec<Track>,
    /// Shared by every copy of the provider, as an account is. The
    /// listener's own playlists are here too ([`Listener::lists`]).
    listener: Arc<Mutex<Listener>>,
    /// When set, every track plays this instead of a `fake://` address.
    stream_url: Option<String>,
    /// When set, the provider reports this resolver's requirements as its
    /// own. It never plays through it.
    needs: Option<Needs>,
    /// Every stream asked for, and the quality it was asked for at.
    /// Shared by every copy of the provider.
    asked: Arc<Mutex<Vec<(TrackId, AudioQuality)>>>,
    /// When set, tracks play in this player and not in azmusic's engine.
    player: Option<FakePlayer>,
    /// How saving goes, and what was asked to be saved. Shared by every
    /// copy of the provider.
    saving: Arc<Mutex<FakeSaving>>,
    /// Lets a save that waits ([`FakeSave::Waits`]) go on, one for each
    /// time it is told.
    save_gate: Arc<tokio::sync::Notify>,
    /// When set, what the user is to be told before the first save.
    save_notice: Option<String>,
    account_streams: Option<String>,
    /// When set, what the user is to agree to before the source is
    /// switched on. Shared by every copy of the provider.
    notice: Arc<Mutex<Option<String>>>,
    /// Whether it is signed in to by an address copied back, and in no
    /// other way.
    pasted_link: bool,
    /// What it does not say it can do, of the things it can.
    lacking: Vec<Capability>,
}

/// How a [`FakeProvider`] answers when asked to save a track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FakeSave {
    /// It writes the audio and a cover where it was told to.
    #[default]
    Works,
    /// It saves as [`FakeSave::Works`] does, and has this to say about
    /// what it saved.
    Noted(String),
    /// It fails with these words and writes nothing.
    Fails(String),
    /// It says, in these words, that the track is not one it saves
    /// ([`ProviderError::NotForSaving`]), and writes nothing.
    Refuses(String),
    /// It waits until [`FakeProvider::let_a_save_go`] is called, then
    /// saves. A save given up meanwhile leaves nothing behind.
    Waits,
    /// It writes the audio beside the folder it was told to use, and says
    /// so: what a provider must never do, and the core must not believe.
    Outside,
    /// It writes the audio elsewhere and leaves a link to it under the
    /// name it was told to use.
    Link,
    /// It says it saved the audio and leaves an empty file.
    Empty,
}

/// What a [`FakeProvider`] keeps about saving.
#[derive(Debug, Default)]
struct FakeSaving {
    /// How every save goes that `of` does not say otherwise about.
    how: FakeSave,
    /// How the saves of single tracks go.
    of: HashMap<TrackId, FakeSave>,
    /// Every save asked for, and the quality it was asked for at.
    asked: Vec<(TrackId, AudioQuality)>,
}

/// Removes what a save had in hand when it is given up or fails.
struct InHand(PathBuf);

impl Drop for InHand {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A quarter of a second of silence as a WAV file: one channel, eight
/// bits, 8000 samples a second.
fn silent_wav() -> Vec<u8> {
    const RATE: u32 = 8000;
    const SAMPLES: u32 = RATE / 4;
    let mut wav = Vec::with_capacity(44 + SAMPLES as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + SAMPLES).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    // The format block: its length, PCM, one channel, the rate, bytes a
    // second, bytes a sample of all channels, bits a sample.
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&SAMPLES.to_le_bytes());
    // Eight-bit samples are unsigned: the middle is silence.
    wav.resize(44 + SAMPLES as usize, 0x80);
    wav
}

/// A square of one colour, eight pixels a side, as a PNG file.
const COVER_PNG: [u8; 74] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x08, 0x02, 0x00, 0x00, 0x00, 0x4b, 0x6d, 0x29,
    0xdc, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf0, 0xaa, 0xe9, 0xc1,
    0x8a, 0x18, 0x86, 0x96, 0x04, 0x00, 0xf4, 0x28, 0x54, 0x81, 0x2a, 0xd8, 0x38, 0x10, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn not_written(error: std::io::Error) -> ProviderError {
    ProviderError::Other(format!("the file could not be written: {error}"))
}

/// A stand-in for a player of the provider's own, one that plays outside
/// azmusic. It makes no sound: it keeps every command it is given, does
/// at once what a real one would do after a moment (told to play, it says
/// it is playing), and reports whatever else a test has it [`say`].
///
/// All copies are the same player.
///
/// [`say`]: FakePlayer::say
#[derive(Debug, Clone, Default)]
pub struct FakePlayer {
    state: Arc<Mutex<FakePlaying>>,
}

/// What a [`FakePlayer`] keeps.
#[derive(Debug, Default)]
struct FakePlaying {
    /// Every command given, with the track of the session it came by.
    commands: Vec<(String, SessionCommand)>,
    /// Where the newest session's events go in.
    reports: Option<tokio::sync::mpsc::UnboundedSender<SessionEvent>>,
    /// When set, every command but a stop fails with this.
    broken: Option<String>,
}

impl FakePlayer {
    /// A player nothing has been played in yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, FakePlaying> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Every command given so far, each with the id of its track, and
    /// forgets them.
    pub fn take_commands(&self) -> Vec<(String, SessionCommand)> {
        std::mem::take(&mut self.state().commands)
    }

    /// Has the newest session report something.
    ///
    /// # Panics
    ///
    /// When nothing was ever played in this player.
    pub fn say(&self, event: SessionEvent) {
        let state = self.state();
        let reports = state.reports.as_ref().expect("a track was played here");
        // A session the core has let go of hears nothing, and need not.
        let _ = reports.send(event);
    }

    /// Makes every command but a stop fail with these words, or with
    /// `None` succeed again.
    pub fn set_broken(&self, why: Option<&str>) {
        self.state().broken = why.map(str::to_owned);
    }

    /// Begins a session for a track, in place of the one before.
    pub fn session(&self, track: &TrackId) -> Box<dyn PlayerSession> {
        let (reports, events) = tokio::sync::mpsc::unbounded_channel();
        self.state().reports = Some(reports.clone());
        Box::new(FakeSession {
            player: self.clone(),
            track: track.raw().to_owned(),
            reports,
            events: tokio::sync::Mutex::new(events),
        })
    }
}

/// One track in a [`FakePlayer`].
struct FakeSession {
    player: FakePlayer,
    track: String,
    reports: tokio::sync::mpsc::UnboundedSender<SessionEvent>,
    events: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<SessionEvent>>,
}

#[async_trait]
impl PlayerSession for FakeSession {
    async fn command(&self, command: SessionCommand) -> Result<()> {
        {
            let mut state = self.player.state();
            state.commands.push((self.track.clone(), command));
            if let Some(why) = state.broken.clone()
                && command != SessionCommand::Stop
            {
                return Err(ProviderError::Other(why));
            }
        }
        let report = match command {
            SessionCommand::Play => SessionEvent::Playing,
            SessionCommand::Pause => SessionEvent::Paused,
            SessionCommand::Seek(position) => SessionEvent::Position(position),
            SessionCommand::Stop | SessionCommand::SetVolume(_) => return Ok(()),
        };
        // The receiver is this session's own, so it is there.
        let _ = self.reports.send(report);
        Ok(())
    }

    async fn next_event(&self) -> SessionEvent {
        match self.events.lock().await.recv().await {
            Some(event) => event,
            // Never: the session holds a sender of its own.
            None => std::future::pending().await,
        }
    }
}

/// A resolver asked only what it needs.
#[derive(Clone)]
struct Needs(Arc<dyn StreamResolver>);

impl std::fmt::Debug for Needs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Needs").field(&self.0.name()).finish()
    }
}

/// The fake service's moods and genres: an id, a name, the colour it is
/// marked with, and whether it is a mood rather than a genre. One has no
/// colour, one a colour near black and one near white, as a real service's
/// can be, and one a name too long for its button.
const CATEGORIES: [(&str, &str, Option<u32>, bool); 14] = [
    ("chill", "Chill", Some(0xA4C5FF), true),
    ("commute", "Commute", Some(0xFFC200), true),
    ("focus", "Focus", Some(0xF2F2F2), true),
    ("late", "Late at night", Some(0x181818), true),
    ("rain", "Rainy days", Some(0x337DFF), true),
    ("wake", "Waking up", Some(0xFFE780), true),
    ("ambient", "Ambient", Some(0x7B3EDB), false),
    ("field", "Field recordings and found sound", None, false),
    ("folk", "Folk & acoustic", Some(0x00A513), false),
    ("jazz", "Jazz", Some(0xE24B00), false),
    ("radio", "Radio drama", Some(0xCCCCCC), false),
    ("shoegaze", "Shoegaze", Some(0xFF6E9C), false),
    ("synth", "Synth", Some(0x00BFA5), false),
    ("tape", "Tape loops", Some(0x606060), false),
];

/// What the playlists under a mood or genre are called, after its name,
/// and the shelf each is on.
const CATEGORY_PLAYLISTS: [(&str, bool); 5] = [
    ("essentials", true),
    ("deep cuts", true),
    ("for beginners", true),
    ("this week", false),
    ("from the archive", false),
];

impl FakeProvider {
    /// A provider with the id `fake` and a fixed demo catalogue.
    pub fn new() -> Self {
        let id = ProviderId::new("fake").expect("static id is valid");
        let artists: Vec<Artist> = [
            ("ar1", "The Placeholders"),
            ("ar2", "Nadia Rowe"),
            ("ar3", "Koji Arai"),
        ]
        .into_iter()
        .map(|(raw, name)| Artist {
            id: ArtistId::new(id.clone(), raw).expect("static id is valid"),
            name: name.to_owned(),
            artwork: Artwork::default(),
        })
        .collect();
        let credit = |artist: usize| ArtistRef {
            id: Some(artists[artist].id.clone()),
            name: artists[artist].name.clone(),
        };
        let albums: Vec<Album> = [
            ("al1", "Test Signals", 0, 2019),
            ("al2", "Lanterns", 1, 2021),
            ("al3", "Afternoons", 2, 2023),
        ]
        .into_iter()
        .map(|(raw, title, artist, year)| Album {
            id: AlbumId::new(id.clone(), raw).expect("static id is valid"),
            title: title.to_owned(),
            artists: vec![credit(artist)],
            year: Some(year),
            artwork: Artwork::default(),
        })
        .collect();
        // Each track is on the album of the artist who made it.
        let tracks: Vec<Track> = [
            ("t1", "Morning Static", 0, 187),
            ("t2", "Paper Lanterns", 1, 214),
            ("t3", "Low Tide Radio", 0, 242),
            ("t4", "Static in the Afternoon", 2, 199),
            ("t5", "Lantern Song", 1, 176),
        ]
        .into_iter()
        .map(|(raw, title, artist, secs)| Track {
            id: TrackId::new(id.clone(), raw).expect("static id is valid"),
            title: title.to_owned(),
            artists: vec![credit(artist)],
            album: Some(AlbumRef {
                id: Some(albums[artist].id.clone()),
                title: albums[artist].title.clone(),
            }),
            duration: Some(Duration::from_secs(secs)),
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        })
        .collect();
        let playlist = Playlist {
            id: PlaylistId::new(id.clone(), "pl1").expect("static id is valid"),
            title: "Static and Lanterns".to_owned(),
            owner: Some("Fake Music".to_owned()),
            track_count: Some(5),
            artwork: Artwork::default(),
            editable: false,
        };
        let mix = OwnList {
            id: PlaylistId::new(id.clone(), "pl2").expect("static id is valid"),
            title: "My Mix".to_owned(),
            description: String::new(),
            privacy: PlaylistPrivacy::Private,
            tracks: vec![tracks[1].id.clone(), tracks[3].id.clone()],
        };
        let listener = Listener {
            lists: vec![mix],
            // The service's playlist and the listener's first.
            lists_made: 2,
            ..Listener::default()
        };
        let podcast = Podcast {
            id: PodcastId::new(id.clone(), "pc1").expect("static id is valid"),
            title: "Signal and Noise".to_owned(),
            author: Some("Vale & Finch".to_owned()),
            description: Some(
                "Two friends take one made-up record apart each week: how it was \
                 recorded, what went wrong, and why it sounds the way it does.\n\n\
                 New episodes when they are ready."
                    .to_owned(),
            ),
            artwork: Artwork::default(),
            subscribed: false,
        };
        // An episode's artist is whoever makes the show, and its album is
        // the show, by title alone.
        let episodes: Vec<Episode> = [
            ("e6", "The Tape That Ate Itself", 44, "2d ago"),
            ("e5", "Forty Takes of One Chord", 63, "Dec 13"),
            ("e4", "A Room With Bad Corners", 38, "Dec 6"),
            ("e3", "The Drummer Was a Metronome", 121, "Nov 29"),
            ("e2", "Who Left the Hum In", 52, "Nov 22"),
            ("e1", "Signal, Meet Noise", 29, "Nov 15"),
        ]
        .into_iter()
        .map(|(raw, title, minutes, published)| Episode {
            track: Track {
                id: TrackId::new(id.clone(), raw).expect("static id is valid"),
                title: title.to_owned(),
                artists: vec![ArtistRef {
                    id: None,
                    name: "Vale & Finch".to_owned(),
                }],
                album: Some(AlbumRef {
                    id: None,
                    title: podcast.title.clone(),
                }),
                duration: Some(Duration::from_secs(minutes * 60)),
                artwork: Artwork::default(),
                explicit: false,
                like: LikeStatus::Indifferent,
            },
            published: Some(published.to_owned()),
            description: Some(format!(
                "In which \"{title}\" is taken apart, slowly.\nNotes and corrections at the end."
            )),
        })
        .collect();
        let uploads: Vec<Track> = [
            ("u1", "Kitchen Demo, Take 3", 131),
            ("u2", "Rehearsal Room, March", 418),
        ]
        .into_iter()
        .map(|(raw, title, secs)| Track {
            id: TrackId::new(id.clone(), raw).expect("static id is valid"),
            title: title.to_owned(),
            artists: vec![ArtistRef {
                id: None,
                name: Self::LISTENER.to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(secs)),
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        })
        .collect();
        Self {
            id,
            tracks,
            albums,
            artists,
            playlist,
            podcast,
            episodes,
            uploads,
            listener: Arc::new(Mutex::new(listener)),
            stream_url: None,
            needs: None,
            asked: Arc::default(),
            player: None,
            saving: Arc::default(),
            save_gate: Arc::default(),
            save_notice: None,
            account_streams: None,
            notice: Arc::default(),
            pasted_link: false,
            lacking: Vec::new(),
        }
    }

    /// What to sign in with: `Credentials::CookieHeader` holding this word.
    pub const SIGN_IN: &'static str = "demo";

    /// The page the sign-in of [`FakeProvider::with_pasted_link`] begins
    /// on. It exists nowhere.
    pub const SIGN_IN_PAGE: &'static str = "https://fake-music.invalid/sign-in";

    /// The address that sign-in ends at, which signs in when it is given
    /// back as [`Credentials::Address`].
    pub const SIGNED_IN_ADDRESS: &'static str = "https://fake-music.invalid/signed-in?code=demo";

    /// The name of the account that signs in.
    pub const LISTENER: &'static str = "Demo Listener";

    /// How many searches the fake service offers for a partly typed one
    /// at most, which is about what a real one does.
    pub const SUGGESTIONS: usize = 7;

    /// The credentials the fake service accepts.
    pub fn credentials() -> Credentials {
        Credentials::CookieHeader(Self::SIGN_IN.to_owned())
    }

    /// The id of a made-up browser that is signed in to the fake service:
    /// signing in with it as [`Credentials::Browser`] works.
    pub const BROWSER: &'static str = "demo";

    /// The id of a made-up browser that is not signed in: signing in with
    /// it fails, in the words a real one would.
    pub const BROWSER_SIGNED_OUT: &'static str = "demo-signed-out";

    /// The streams asked for so far, each with the quality it was asked
    /// for at, in order.
    pub fn asked(&self) -> Vec<(TrackId, AudioQuality)> {
        self.asked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn listener(&self) -> MutexGuard<'_, Listener> {
        self.listener
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn saving(&self) -> MutexGuard<'_, FakeSaving> {
        self.saving
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The saves asked for so far, each with the quality it was asked
    /// for at, in order. A stream asked for is not among them: see
    /// [`FakeProvider::asked`].
    pub fn saves_asked(&self) -> Vec<(TrackId, AudioQuality)> {
        self.saving().asked.clone()
    }

    /// Makes every save from now on go this way, but for the tracks
    /// [`FakeProvider::set_save_of`] says otherwise about.
    pub fn set_saves(&self, how: FakeSave) {
        self.saving().how = how;
    }

    /// Makes the saves of one track go this way from now on.
    pub fn set_save_of(&self, track: &TrackId, how: FakeSave) {
        self.saving().of.insert(track.clone(), how);
    }

    /// Lets one save that waits ([`FakeSave::Waits`]) go on: the one
    /// waiting now, or else the next to wait.
    pub fn let_a_save_go(&self) {
        self.save_gate.notify_one();
    }

    /// The file every track plays, when [`FakeProvider::with_stream_url`]
    /// named one on this computer that is there, and the ending to save a
    /// copy of it under.
    fn audio_on_disk(&self) -> Option<(PathBuf, String)> {
        let url = self.stream_url.as_deref()?;
        let path = Path::new(url.strip_prefix("file://").unwrap_or(url));
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        let ending = path.extension()?.to_str()?.to_ascii_lowercase();
        crate::is_extension(&ending).then(|| (path.to_owned(), ending))
    }

    /// The listener, if signed in.
    fn account(&self) -> Result<MutexGuard<'_, Listener>> {
        let listener = self.listener();
        if listener.signed_in {
            Ok(listener)
        } else {
            Err(ProviderError::AuthRequired)
        }
    }

    /// Tracks as the listener sees them: with their rating, when signed
    /// in.
    fn rated(&self, tracks: impl IntoIterator<Item = Track>) -> Vec<Track> {
        let listener = self.listener();
        tracks
            .into_iter()
            .map(|mut track| {
                if listener.signed_in {
                    track.like = listener.ratings.get(&track.id).copied().unwrap_or_default();
                }
                track
            })
            .collect()
    }

    /// The listener's own playlists as they are now, the newest first.
    /// They are the listener's to edit once signed in.
    fn lists_now(&self) -> Vec<(Playlist, Vec<Track>)> {
        let (lists, signed_in) = {
            let listener = self.listener();
            (listener.lists.clone(), listener.signed_in)
        };
        lists
            .into_iter()
            .map(|list| {
                let tracks: Vec<Track> = list
                    .tracks
                    .iter()
                    .filter_map(|id| self.tracks.iter().find(|track| &track.id == id))
                    .cloned()
                    .collect();
                let playlist = Playlist {
                    id: list.id,
                    title: list.title,
                    owner: Some(Self::LISTENER.to_owned()),
                    track_count: u32::try_from(tracks.len()).ok(),
                    artwork: Artwork::default(),
                    editable: signed_in,
                };
                (playlist, self.rated(tracks))
            })
            .collect()
    }

    /// The listener's own playlists as rows of a list.
    fn own_playlists(&self) -> impl Iterator<Item = Item> {
        self.lists_now()
            .into_iter()
            .map(|(playlist, _)| Item::Playlist(playlist))
    }

    /// What the service was told was played, in the order it was told:
    /// every call to [`Provider::report_played`] that it took.
    pub fn played(&self) -> Vec<TrackId> {
        self.listener().played.clone()
    }

    /// What one of the listener's own playlists says about itself and who
    /// may see it, if there is such a playlist.
    pub fn playlist_details(&self, playlist: &PlaylistId) -> Option<(String, PlaylistPrivacy)> {
        self.listener()
            .lists
            .iter()
            .find(|list| &list.id == playlist)
            .map(|list| (list.description.clone(), list.privacy))
    }

    /// The playlist in place `place` under the mood or genre in place
    /// `category`: its tracks are the first five of the catalogue, begun
    /// somewhere else for each.
    fn category_playlist(&self, category: usize, place: usize) -> Option<(Playlist, Vec<Track>)> {
        let (raw, name, ..) = CATEGORIES.get(category)?;
        let (suffix, _) = CATEGORY_PLAYLISTS.get(place)?;
        let tracks: Vec<Track> = self.tracks[..5]
            .iter()
            .cycle()
            .skip(category + place)
            .take(4)
            .cloned()
            .collect();
        let playlist = Playlist {
            id: PlaylistId::new(self.id.clone(), format!("mood-{raw}-{place}")).ok()?,
            title: format!("{name}: {suffix}"),
            owner: Some("Fake Music".to_owned()),
            track_count: u32::try_from(tracks.len()).ok(),
            artwork: Artwork::default(),
            editable: false,
        };
        Some((playlist, self.rated(tracks)))
    }

    /// The playlist under a mood or genre that has this id, if it is one.
    fn category_playlist_named(&self, id: &PlaylistId) -> Option<(Playlist, Vec<Track>)> {
        let (raw, place) = id.raw().strip_prefix("mood-")?.rsplit_once('-')?;
        let category = CATEGORIES.iter().position(|(known, ..)| *known == raw)?;
        self.category_playlist(category, place.parse().ok()?)
    }

    /// The tracks on an album, in the catalogue's order.
    fn tracks_on(&self, album: &AlbumId) -> Vec<Track> {
        self.tracks
            .iter()
            .filter(|track| track.album.as_ref().and_then(|a| a.id.as_ref()) == Some(album))
            .cloned()
            .collect()
    }

    /// The tracks credited to an artist.
    fn tracks_by(&self, artist: &ArtistId) -> Vec<Track> {
        self.tracks
            .iter()
            .filter(|track| track.artists.iter().any(|a| a.id.as_ref() == Some(artist)))
            .cloned()
            .collect()
    }

    /// The podcast as the listener sees it: followed or not.
    fn show(&self) -> Podcast {
        Podcast {
            subscribed: self.listener().follows,
            ..self.podcast.clone()
        }
    }

    /// Whether a track is an episode of the podcast.
    fn is_episode(&self, track: &TrackId) -> bool {
        self.episodes
            .iter()
            .any(|episode| &episode.track.id == track)
    }

    /// Every place the service was told of
    /// ([`Provider::note_position`]), in the order it was told.
    pub fn noted(&self) -> Vec<(TrackId, Listened)> {
        self.listener().noted.clone()
    }

    /// Every track whose place was asked for ([`Provider::resume_at`]),
    /// in the order it was asked.
    pub fn resumes_asked(&self) -> Vec<TrackId> {
        self.listener().resumes_asked.clone()
    }

    /// Whether an episode was heard to its end.
    pub fn heard_out(&self, track: &TrackId) -> bool {
        self.listener().heard_out.contains(track)
    }

    /// Makes the provider not say that it can do something it can, as a
    /// service without it would not.
    #[must_use]
    pub fn without(mut self, capability: Capability) -> Self {
        self.lacking.push(capability);
        self
    }

    /// Makes every track play `url`, so a real audio engine has something
    /// to play. Without this, tracks resolve to `fake://` addresses that
    /// only a test engine accepts.
    #[must_use]
    pub fn with_stream_url(mut self, url: impl Into<String>) -> Self {
        self.stream_url = Some(url.into());
        self
    }

    /// Makes every track play in `player`, outside azmusic, as with a
    /// service whose audio must go through its own.
    #[must_use]
    pub fn with_player(mut self, player: FakePlayer) -> Self {
        self.player = Some(player);
        self
    }

    /// Gives the provider something the user is to be told, and to agree
    /// to, before it saves a track for the first time
    /// ([`Provider::save_notice`]). Without this it has nothing to say.
    #[must_use]
    pub fn with_save_notice(mut self, words: impl Into<String>) -> Self {
        self.save_notice = Some(words.into());
        self
    }

    /// Has the provider say what it means to have audio asked for as the
    /// user's account ([`Provider::account_streams`]), which is all that
    /// becomes of it: its streams are the same either way.
    #[must_use]
    pub fn with_account_streams(mut self, words: impl Into<String>) -> Self {
        self.account_streams = Some(words.into());
        self
    }

    /// Gives the provider something the user is to agree to before it is
    /// switched on at all ([`Provider::notice`]). Without this it has
    /// nothing to say.
    #[must_use]
    pub fn with_notice(self, words: impl Into<String>) -> Self {
        self.set_notice(Some(words.into()));
        self
    }

    /// Changes what the user is to agree to, as a newer version of an
    /// add-on may; `None` for nothing any more.
    pub fn set_notice(&self, words: Option<String>) {
        *self
            .notice
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = words;
    }

    /// Makes [`SignInMethod::PastedLink`] the one way to sign in: a page
    /// to open ([`FakeProvider::SIGN_IN_PAGE`]) and the address it ends
    /// at to copy back ([`FakeProvider::SIGNED_IN_ADDRESS`]).
    #[must_use]
    pub fn with_pasted_link(mut self) -> Self {
        self.pasted_link = true;
        self
    }

    /// Makes the provider report what `resolver` needs from the computer
    /// as its own requirements, though it goes on playing without it. The
    /// fake provider needs nothing; this is how the notice about a missing
    /// program can be seen with the made-up catalogue.
    #[must_use]
    pub fn with_requirements_of(mut self, resolver: Arc<dyn StreamResolver>) -> Self {
        self.needs = Some(Needs(resolver));
        self
    }

    /// How many songs of the library come at a time.
    const LIBRARY_PART: usize = 100;

    /// The songs in the listener's library: a few of the catalogue proper,
    /// and all that were generated.
    fn own_tracks(&self) -> impl Iterator<Item = &Track> {
        let generated = |track: &&Track| track.title.starts_with("Generated Track ");
        self.tracks
            .iter()
            .take(3)
            .chain(self.tracks.iter().filter(generated))
    }

    /// Adds `count` generated tracks to the catalogue, all matching the
    /// search "track", and to the songs in the listener's library, which
    /// then come in parts. For trying the interface with a long list.
    #[must_use]
    pub fn with_generated(mut self, count: usize) -> Self {
        const ARTISTS: [&str; 4] = [
            "The Placeholders",
            "Nadia Rowe",
            "Koji Arai",
            "Vale & Finch",
        ];
        let id = self.id.clone();
        self.tracks.extend((1..=count).map(|n| Track {
            id: TrackId::new(id.clone(), format!("g{n}")).expect("generated id is valid"),
            title: format!("Generated Track {n}"),
            artists: vec![ArtistRef {
                id: None,
                name: ARTISTS[n % ARTISTS.len()].to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(120 + (n as u64 * 37) % 240)),
            artwork: Artwork::default(),
            explicit: n % 9 == 0,
            like: LikeStatus::Indifferent,
        }));
        self
    }

    /// The whole catalogue.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Everything that plays: the catalogue, the podcast's episodes and
    /// what the listener uploaded.
    fn playable(&self) -> impl Iterator<Item = &Track> {
        self.tracks
            .iter()
            .chain(self.episodes.iter().map(|episode| &episode.track))
            .chain(&self.uploads)
    }

    /// How many comments are under a track. The first track has enough
    /// for three parts, the second fewer than one part, the rest none.
    fn comment_count(&self, track: &TrackId) -> usize {
        match self.tracks.iter().position(|known| &known.id == track) {
            Some(0) => 2 * Self::COMMENTS_AT_A_TIME + 7,
            Some(1) => 3,
            _ => 0,
        }
    }

    /// How many comments one answer holds.
    pub const COMMENTS_AT_A_TIME: usize = 20;

    /// The made-up comment at a place in the list under a track.
    fn comment(track: &TrackId, at: usize) -> Comment {
        const AUTHORS: [&str; 6] = [
            "@tape-hiss",
            "@lanternkeeper",
            "@mornings_only",
            "@fourtrack",
            "@quietcorner",
            "@static.and.sons",
        ];
        const WORDS: [&str; 7] = [
            "Found this on a late drive and had to pull over.",
            "The second verse is the whole song for me.",
            "Whoever mixed the drums deserves a holiday.",
            "Came back after years. It still sounds like the first time.\nNothing else to add.",
            "<b>Not bold</b>, and https://example.invalid/not-a-link is not a link.",
            "My dad played this on Sundays. I play it on Sundays now.",
            "Three minutes in, when everything drops out. That.",
        ];
        const AGES: [&str; 5] = [
            "2 days ago",
            "3 weeks ago",
            "10 months ago",
            "2 years ago (edited)",
            "7 years ago",
        ];
        let likes = (at * 37 + 11) % 700;
        Comment {
            id: format!("{}-c{}", track.raw(), at + 1),
            author: AUTHORS[at % AUTHORS.len()].to_owned(),
            author_avatar: None,
            by_artist: at == 3,
            text: WORDS[at % WORDS.len()].to_owned(),
            published: AGES[at % AGES.len()].to_owned(),
            likes: if at % 6 == 5 {
                String::new()
            } else {
                likes.to_string()
            },
            replies: match (at * 5) % 4 {
                0 => String::new(),
                replies => replies.to_string(),
            },
        }
    }
}

/// One of the listener's own playlists, to change. Any other playlist is
/// not the listener's to change.
fn own<'a>(listener: &'a mut Listener, playlist: &PlaylistId) -> Result<&'a mut OwnList> {
    listener
        .lists
        .iter_mut()
        .find(|list| &list.id == playlist)
        .ok_or_else(|| ProviderError::Other("that playlist is not yours".into()))
}

impl Default for FakeProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for FakeProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Fake Music"
    }

    fn capabilities(&self) -> Capabilities {
        let plays = self.player.iter().map(|_| Capability::OwnPlayer);
        let all = plays
            .collect::<Capabilities>()
            .with(Capability::Subscriptions)
            .with(Capability::Positions)
            .with(Capability::SubscriptionImport)
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Explore)
            .with(Capability::Moods)
            .with(Capability::Search)
            .with(Capability::SearchSuggestions)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::History)
            .with(Capability::Rating)
            .with(Capability::PlaylistEditing)
            .with(Capability::Radio)
            .with(Capability::Lyrics)
            .with(Capability::PlayReporting)
            .with(Capability::Comments)
            .with(Capability::Podcasts)
            .with(Capability::Uploads)
            .with(Capability::Saving);
        all.iter()
            .filter(|capability| !self.lacking.contains(capability))
            .collect()
    }

    async fn auth_state(&self) -> AuthState {
        if self.listener().signed_in {
            AuthState::SignedIn(Account {
                name: Self::LISTENER.to_owned(),
                avatar_url: None,
                premium: Some(false),
            })
        } else {
            AuthState::SignedOut
        }
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        match credentials {
            // What was given is in no error: a real one is a secret.
            Credentials::Address(address) if self.pasted_link => {
                if address.trim() != Self::SIGNED_IN_ADDRESS {
                    return Err(ProviderError::Other(
                        "That is not the address Fake Music's sign-in page ends at.".into(),
                    ));
                }
                self.listener().signed_in = true;
                Ok(Account {
                    name: Self::LISTENER.to_owned(),
                    avatar_url: None,
                    premium: Some(false),
                })
            }
            Credentials::CookieHeader(word) if word.trim() == Self::SIGN_IN => {
                self.listener().signed_in = true;
                Ok(Account {
                    name: Self::LISTENER.to_owned(),
                    avatar_url: None,
                    premium: Some(false),
                })
            }
            Credentials::Browser(id) if id == Self::BROWSER => {
                self.listener().signed_in = true;
                Ok(Account {
                    name: Self::LISTENER.to_owned(),
                    avatar_url: None,
                    premium: Some(false),
                })
            }
            Credentials::Browser(id) if id == Self::BROWSER_SIGNED_OUT => {
                Err(ProviderError::Other(
                    "Demo Browser (signed out) is not signed in to Fake Music. Sign in to it \
                     there, then try again."
                        .into(),
                ))
            }
            Credentials::Browser(_) => Err(ProviderError::Other(
                "Fake Music cannot read that browser".into(),
            )),
            _ => Err(ProviderError::Other(format!(
                "Fake Music is signed in to with the word {}",
                Self::SIGN_IN
            ))),
        }
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        if self.pasted_link {
            vec![SignInMethod::PastedLink]
        } else {
            vec![SignInMethod::Browser, SignInMethod::Cookies]
        }
    }

    fn notice(&self) -> Option<String> {
        self.notice
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    async fn sign_in_page(&self) -> Result<String> {
        if self.pasted_link {
            Ok(Self::SIGN_IN_PAGE.to_owned())
        } else {
            Err(ProviderError::Unsupported(Capability::Auth))
        }
    }

    /// Two made-up browsers, whatever the computer has: one that is
    /// signed in and one that is not, so both ends of reading a sign-in
    /// out of a browser can be seen with no browser and no service.
    async fn sign_in_browsers(&self) -> Vec<Browser> {
        vec![
            Browser {
                id: Self::BROWSER.to_owned(),
                name: "Demo Browser".to_owned(),
            },
            Browser {
                id: Self::BROWSER_SIGNED_OUT.to_owned(),
                name: "Demo Browser (signed out)".to_owned(),
            },
        ]
    }

    async fn sign_out(&self) -> Result<()> {
        self.listener().signed_in = false;
        Ok(())
    }

    async fn home(&self) -> Result<Page> {
        let shelf = |title: &str, items: Vec<Item>| Shelf {
            title: title.into(),
            items,
        };
        let picks = self.rated(self.tracks.iter().take(4).cloned());
        Ok(Page {
            title: "Home".into(),
            shelves: vec![
                shelf("Quick picks", picks.into_iter().map(Item::Track).collect()),
                shelf(
                    "Albums for you",
                    self.albums.iter().cloned().map(Item::Album).collect(),
                ),
                shelf(
                    "Playlists",
                    std::iter::once(Item::Playlist(self.playlist.clone()))
                        .chain(self.own_playlists())
                        .collect(),
                ),
            ],
        })
    }

    async fn explore(&self) -> Result<Page> {
        Ok(Page {
            title: "Explore".into(),
            shelves: vec![
                Shelf {
                    title: "New albums".into(),
                    items: self.albums.iter().rev().cloned().map(Item::Album).collect(),
                },
                Shelf {
                    title: "Trending".into(),
                    items: self
                        .rated(self.tracks.iter().take(5).rev().cloned())
                        .into_iter()
                        .map(Item::Track)
                        .collect(),
                },
            ],
        })
    }

    async fn moods(&self) -> Result<Page> {
        let group = |title: &str, moods: bool| Shelf {
            title: title.into(),
            items: CATEGORIES
                .iter()
                .filter(|(.., mood)| *mood == moods)
                .filter_map(|(raw, name, color, _)| {
                    Some(Item::Category(Category {
                        id: CategoryId::new(self.id.clone(), *raw).ok()?,
                        title: (*name).to_owned(),
                        color: *color,
                    }))
                })
                .collect(),
        };
        Ok(Page {
            title: "Moods & genres".into(),
            shelves: vec![group("Moods & moments", true), group("Genres", false)],
        })
    }

    async fn category(&self, id: &CategoryId) -> Result<Page> {
        let found = CATEGORIES
            .iter()
            .position(|(raw, ..)| *raw == id.raw())
            .filter(|_| id.provider() == &self.id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let name = CATEGORIES[found].1;
        let shelf = |title: String, first: bool| Shelf {
            title,
            items: (0..CATEGORY_PLAYLISTS.len())
                .filter(|place| CATEGORY_PLAYLISTS[*place].1 == first)
                .filter_map(|place| self.category_playlist(found, place))
                .map(|(playlist, _)| Item::Playlist(playlist))
                .collect(),
        };
        Ok(Page {
            title: name.to_owned(),
            shelves: vec![
                shelf(format!("{name} playlists"), true),
                shelf("New this week".to_owned(), false),
            ],
        })
    }

    async fn library_part(
        &self,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart> {
        let gone = || ProviderError::NotFound("the rest of that part of the library".into());
        let from = match more {
            None => 0,
            Some(more) => more.parse().map_err(|_| gone())?,
        };
        let items = match more {
            None => self.library(section).await?,
            Some(_) if section == LibrarySection::Tracks => {
                drop(self.account()?);
                let own = self.own_tracks().skip(from).take(Self::LIBRARY_PART);
                let tracks = self.rated(own.cloned());
                tracks.into_iter().map(Item::Track).collect()
            }
            Some(_) => return Err(gone()),
        };
        let to = from + items.len();
        let goes_on = section == LibrarySection::Tracks && to < self.own_tracks().count();
        Ok(LibraryPart {
            items,
            more: goes_on.then(|| to.to_string()),
        })
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        drop(self.account()?);
        let tracks = |tracks: Vec<Track>| self.rated(tracks).into_iter().map(Item::Track).collect();
        Ok(match section {
            LibrarySection::Playlists => self
                .own_playlists()
                .chain([Item::Playlist(self.playlist.clone())])
                .collect(),
            LibrarySection::Tracks => {
                let own = self.own_tracks();
                tracks(own.take(Self::LIBRARY_PART).cloned().collect())
            }
            LibrarySection::Albums => self
                .albums
                .iter()
                .take(2)
                .cloned()
                .map(Item::Album)
                .collect(),
            LibrarySection::Artists => self
                .artists
                .iter()
                .take(2)
                .cloned()
                .map(Item::Artist)
                .collect(),
            LibrarySection::Liked => {
                let liked: Vec<Track> = {
                    let listener = self.listener();
                    self.tracks
                        .iter()
                        .filter(|track| listener.ratings.get(&track.id) == Some(&LikeStatus::Liked))
                        .cloned()
                        .collect()
                };
                tracks(liked)
            }
            // What the service was told was played, the latest first,
            // then what the listener is made up to have heard before.
            LibrarySection::History => {
                let played = self.played();
                let mut heard: Vec<Track> = Vec::new();
                let before = self.tracks.iter().skip(2).take(3);
                let told = played
                    .iter()
                    .rev()
                    .filter_map(|id| self.tracks.iter().find(|track| &track.id == id));
                for track in told.chain(before) {
                    if !heard.iter().any(|listed| listed.id == track.id) {
                        heard.push(track.clone());
                    }
                }
                tracks(heard)
            }
            LibrarySection::Podcasts => {
                let show = self.show();
                show.subscribed
                    .then_some(Item::Podcast(show))
                    .into_iter()
                    .collect()
            }
            LibrarySection::Uploads => tracks(self.uploads.clone()),
        })
    }

    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        self.track(track).await?;
        let mut listener = self.account()?;
        if status == LikeStatus::Indifferent {
            listener.ratings.remove(track);
        } else {
            listener.ratings.insert(track.clone(), status);
        }
        Ok(())
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        for track in tracks {
            self.track(track).await?;
        }
        let mut listener = self.account()?;
        own(&mut listener, playlist)?
            .tracks
            .extend(tracks.iter().cloned());
        Ok(())
    }

    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let mut listener = self.account()?;
        own(&mut listener, playlist)?
            .tracks
            .retain(|kept| !tracks.contains(kept));
        Ok(())
    }

    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        for track in &new.tracks {
            self.track(track).await?;
        }
        let title = new.title.trim();
        if title.is_empty() {
            return Err(ProviderError::Other("a playlist needs a title".into()));
        }
        let id = {
            let mut listener = self.account()?;
            listener.lists_made += 1;
            let raw = format!("pl{}", listener.lists_made);
            let id = PlaylistId::new(self.id.clone(), raw).expect("generated id is valid");
            listener.lists.insert(
                0,
                OwnList {
                    id: id.clone(),
                    title: title.to_owned(),
                    description: new.description.trim().to_owned(),
                    privacy: new.privacy,
                    tracks: new.tracks.clone(),
                },
            );
            id
        };
        Ok(self.playlist(&id).await?.0)
    }

    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let mut listener = self.account()?;
        let list = own(&mut listener, playlist)?;
        if let Some(title) = title {
            if title.trim().is_empty() {
                return Err(ProviderError::Other("a playlist needs a title".into()));
            }
            list.title = title.trim().to_owned();
        }
        if let Some(description) = description {
            list.description = description.trim().to_owned();
        }
        Ok(())
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let mut listener = self.account()?;
        own(&mut listener, playlist)?;
        listener.lists.retain(|list| &list.id != playlist);
        Ok(())
    }

    async fn report_played(&self, track: &TrackId) -> Result<()> {
        self.track(track).await?;
        self.account()?.played.push(track.clone());
        Ok(())
    }

    /// `https://fake.example/track/<id>` points at a track, and likewise
    /// `album`, `artist`, `playlist` and `podcast`.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let (kind, raw) = url.strip_prefix("https://fake.example/")?.split_once('/')?;
        let id = self.id.clone();
        match kind {
            "track" => TrackId::new(id, raw).ok().map(LinkTarget::Track),
            "album" => AlbumId::new(id, raw).ok().map(LinkTarget::Album),
            "artist" => ArtistId::new(id, raw).ok().map(LinkTarget::Artist),
            "playlist" => PlaylistId::new(id, raw).ok().map(LinkTarget::Playlist),
            "podcast" => PodcastId::new(id, raw).ok().map(LinkTarget::Podcast),
            _ => None,
        }
    }

    async fn requirements(&self) -> Vec<Requirement> {
        match &self.needs {
            Some(Needs(resolver)) => resolver.requirements().await,
            None => Vec::new(),
        }
    }

    fn track_url(&self, track: &TrackId) -> Option<String> {
        Some(format!("https://fake.example/track/{}", track.raw()))
    }

    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        self.track(track).await?;
        self.asked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((track.clone(), options.quality));
        if let Some(player) = &self.player {
            return Ok(Playback::Session(player.session(track)));
        }
        let url = match &self.stream_url {
            Some(url) => url.clone(),
            None => format!("fake://{}", track.raw()),
        };
        Ok(Playback::Stream(StreamDescriptor::from_url(url)))
    }

    fn account_streams(&self) -> Option<String> {
        self.account_streams.clone()
    }

    fn save_notice(&self) -> Option<String> {
        self.save_notice.clone()
    }

    /// Writes a quarter of a second of silence as the track's audio, or a
    /// copy of the file every track plays where there is one
    /// ([`FakeProvider::with_stream_url`]), and a small square as its
    /// cover. [`FakeProvider::set_saves`] has it go wrong.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<SavedFile> {
        self.track(&track.id).await?;
        let how = {
            let mut saving = self.saving();
            saving.asked.push((track.id.clone(), options.quality));
            saving.of.get(&track.id).unwrap_or(&saving.how).clone()
        };
        let unusable = || ProviderError::Other("the place to save to cannot be used".into());
        match &how {
            FakeSave::Fails(why) => return Err(ProviderError::Other(why.clone())),
            FakeSave::Refuses(why) => return Err(ProviderError::NotForSaving(why.clone())),
            FakeSave::Waits => {
                // What a real one has in hand while it fetches. Gone
                // again when the wait is over or given up.
                let in_hand = InHand(target.scratch());
                std::fs::write(&in_hand.0, b"half a song").map_err(not_written)?;
                self.save_gate.notified().await;
            }
            _ => {}
        }
        let (bytes, ending) = match self.audio_on_disk() {
            Some((path, ending)) => (std::fs::read(path).map_err(not_written)?, ending),
            None => (silent_wav(), "wav".to_owned()),
        };
        let audio = target.audio(&ending).ok_or_else(unusable)?;
        // Where a provider must never write: beside the folder it was
        // given.
        let beside = || {
            let folder = target.folder.parent().ok_or_else(unusable)?;
            Ok::<_, ProviderError>(folder.join(format!("{}.{ending}", target.stem)))
        };
        match &how {
            FakeSave::Outside => {
                let beside = beside()?;
                std::fs::write(&beside, &bytes).map_err(not_written)?;
                return Ok(SavedFile {
                    audio: beside,
                    cover: None,
                    note: None,
                });
            }
            FakeSave::Link => {
                let beside = beside()?;
                std::fs::write(&beside, &bytes).map_err(not_written)?;
                std::os::unix::fs::symlink(&beside, &audio).map_err(not_written)?;
                return Ok(SavedFile {
                    audio,
                    cover: None,
                    note: None,
                });
            }
            FakeSave::Empty => {
                std::fs::write(&audio, b"").map_err(not_written)?;
                return Ok(SavedFile {
                    audio,
                    cover: None,
                    note: None,
                });
            }
            FakeSave::Works
            | FakeSave::Noted(_)
            | FakeSave::Waits
            | FakeSave::Fails(_)
            | FakeSave::Refuses(_) => {}
        }
        std::fs::write(&audio, &bytes).map_err(not_written)?;
        // A cover that cannot be written is no reason for a save to fail.
        let cover = target
            .cover("png")
            .filter(|cover| std::fs::write(cover, COVER_PNG).is_ok());
        let note = match how {
            FakeSave::Noted(note) => Some(note),
            _ => None,
        };
        Ok(SavedFile { audio, cover, note })
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let needle = query.text.to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&needle);
        let tracks = || {
            self.tracks
                .iter()
                .filter(|t| has(&t.title) || has(&t.artist_line()))
                .cloned()
                .map(Item::Track)
        };
        let albums = || {
            self.albums
                .iter()
                .filter(|a| has(&a.title) || a.artists.iter().any(|by| has(&by.name)))
                .cloned()
                .map(Item::Album)
        };
        let artists = || {
            self.artists
                .iter()
                .filter(|a| has(&a.name))
                .cloned()
                .map(Item::Artist)
        };
        let playlists = || {
            std::iter::once(Item::Playlist(self.playlist.clone()))
                .chain(self.own_playlists())
                .filter(|item| matches!(item, Item::Playlist(p) if has(&p.title)))
        };
        let podcasts = || {
            [self.show()]
                .into_iter()
                .filter(|p| has(&p.title) || p.author.as_deref().is_some_and(has))
                .map(Item::Podcast)
        };
        let episodes = || {
            self.episodes
                .iter()
                .filter(|e| has(&e.track.title) || has(&self.podcast.title))
                .cloned()
                .map(Item::Episode)
        };
        let shelf = |title: &str, items: Vec<Item>| Shelf {
            title: title.into(),
            items,
        };
        Ok(match query.filter {
            // Everything at once: the artist whose name matches is singled
            // out, and the rest come as one mixed list, songs first.
            None => SearchResults {
                top: artists().next(),
                shelves: vec![shelf(
                    "",
                    tracks()
                        .chain(albums())
                        .chain(artists())
                        .chain(playlists())
                        .chain(podcasts())
                        .collect(),
                )],
            },
            Some(SearchFilter::Podcasts) => SearchResults {
                top: None,
                shelves: vec![shelf("Podcasts", podcasts().collect())],
            },
            Some(SearchFilter::Episodes) => SearchResults {
                top: None,
                shelves: vec![shelf("Episodes", episodes().collect())],
            },
            Some(SearchFilter::Tracks) => SearchResults {
                top: None,
                shelves: vec![shelf("Songs", tracks().collect())],
            },
            Some(SearchFilter::Albums) => SearchResults {
                top: None,
                shelves: vec![shelf("Albums", albums().collect())],
            },
            Some(SearchFilter::Artists) => SearchResults {
                top: None,
                shelves: vec![shelf("Artists", artists().collect())],
            },
            Some(SearchFilter::Playlists) => SearchResults {
                top: None,
                shelves: vec![shelf("Playlists", playlists().collect())],
            },
        })
    }

    /// The names in the catalogue that hold what was typed, those that
    /// start with it first: each is a search that finds something.
    async fn search_suggestions(&self, prefix: &str) -> Result<Vec<SearchSuggestion>> {
        let typed = prefix.trim_start();
        if typed.is_empty() {
            return Ok(Vec::new());
        }
        let needle = typed.to_lowercase();
        let names = self
            .tracks
            .iter()
            .map(|track| track.title.as_str())
            .chain(self.albums.iter().map(|album| album.title.as_str()))
            .chain(self.artists.iter().map(|artist| artist.name.as_str()))
            // The listener's own playlists are theirs, and not offered.
            .chain([self.playlist.title.as_str()]);
        let mut starting: Vec<&str> = Vec::new();
        let mut holding: Vec<&str> = Vec::new();
        for name in names {
            let lower = name.to_lowercase();
            let list = if lower.starts_with(&needle) {
                &mut starting
            } else if lower.contains(&needle) {
                &mut holding
            } else {
                continue;
            };
            // The generated tracks alone would fill both many times over.
            if list.len() < Self::SUGGESTIONS && !list.contains(&name) {
                list.push(name);
            }
        }
        Ok(starting
            .into_iter()
            .chain(holding)
            .take(Self::SUGGESTIONS)
            .map(|name| SearchSuggestion::marking(name, typed))
            .collect())
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let album = self
            .albums
            .iter()
            .find(|album| &album.id == id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        Ok((album.clone(), self.tracks_on(id)))
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let artist = self
            .artists
            .iter()
            .find(|artist| &artist.id == id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let albums = self
            .albums
            .iter()
            .filter(|album| album.artists.iter().any(|by| by.id.as_ref() == Some(id)))
            .cloned()
            .map(Item::Album)
            .collect();
        let page = Page {
            title: artist.name.clone(),
            shelves: vec![
                Shelf {
                    title: "Top songs".into(),
                    items: self.tracks_by(id).into_iter().map(Item::Track).collect(),
                },
                Shelf {
                    title: "Albums".into(),
                    items: albums,
                },
            ],
        };
        Ok((artist.clone(), page))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        if let Some(own) = self.lists_now().into_iter().find(|(own, _)| &own.id == id) {
            return Ok(own);
        }
        if id.provider() == &self.id
            && let Some(found) = self.category_playlist_named(id)
        {
            return Ok(found);
        }
        if id != &self.playlist.id {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        Ok((
            self.playlist.clone(),
            self.rated(self.tracks[..5].iter().cloned()),
        ))
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let track = self
            .playable()
            .find(|t| &t.id == id)
            .cloned()
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        Ok(self.rated([track]).remove(0))
    }

    /// Made-up words for three of the five tracks, one of them with the
    /// time each line is sung at, and none for the rest.
    async fn lyrics(&self, track: &TrackId) -> Result<Option<Lyrics>> {
        self.track(track).await?;
        let lines: &[&str] = match track.raw() {
            "t1" => &[
                "Static on the kitchen radio",
                "Somebody is tuning in the day",
                "",
                "Every station says good morning",
                "In a slightly different way",
            ],
            "t2" => &[
                "Paper lanterns on the water",
                "One for every word unsaid",
                "",
                "Watch them drifting to the harbour",
                "Little lights and little threads",
                "",
                "Paper lanterns, paper lanterns",
                "Carry on ahead",
            ],
            "t4" => &["The afternoon is made of static", "And nobody minds"],
            _ => return Ok(None),
        };
        // The second track's lines come four seconds apart, the first
        // after two, so that lyrics kept in time can be seen without a
        // service that has any.
        let body = if track.raw() == "t2" {
            LyricsBody::Synced(
                lines
                    .iter()
                    .zip(0_u64..)
                    .map(|(text, n)| LyricLine {
                        start: Duration::from_secs(2 + 4 * n),
                        text: (*text).to_owned(),
                    })
                    .collect(),
            )
        } else {
            LyricsBody::Plain(lines.join("\n"))
        };
        Ok(Some(Lyrics {
            body,
            source: "Source: Fake Music".to_owned(),
        }))
    }

    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
        if id != &self.podcast.id {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        Ok((self.show(), self.episodes.clone()))
    }

    /// Following takes an account, as the library does.
    async fn set_subscribed(&self, podcast: &PodcastId, on: bool) -> Result<()> {
        if podcast != &self.podcast.id {
            return Err(ProviderError::NotFound(podcast.to_string()));
        }
        self.account()?.follows = on;
        Ok(())
    }

    /// An episode goes on from where it was left. A song has no such
    /// place, whatever was noted of it.
    async fn resume_at(&self, track: &TrackId) -> Result<Option<Duration>> {
        self.track(track).await?;
        let mut listener = self.listener();
        remember(&mut listener.resumes_asked, track.clone());
        Ok(listener.places.get(track).copied())
    }

    async fn note_position(&self, track: &TrackId, heard: Listened) -> Result<()> {
        self.track(track).await?;
        let mut listener = self.listener();
        remember(&mut listener.noted, (track.clone(), heard));
        if !self.is_episode(track) {
            return Ok(());
        }
        match heard {
            Listened::SoFar(place) | Listened::LeftAt(place) if place.is_zero() => {
                listener.places.remove(track);
            }
            Listened::SoFar(place) | Listened::LeftAt(place) => {
                listener.places.insert(track.clone(), place);
            }
            Listened::ToTheEnd => {
                listener.places.remove(track);
                listener.heard_out.insert(track.clone());
            }
        }
        Ok(())
    }

    /// Follows the one podcast for any list that says it is one, however
    /// many shows the list names: the fake service has no other.
    async fn import_subscriptions(&self, list: &[u8]) -> Result<Imported> {
        let mut listener = self.account()?;
        if !String::from_utf8_lossy(list).contains("<opml") {
            return Err(ProviderError::Other(
                "That file is not a list of podcasts (OPML).".into(),
            ));
        }
        let shows = String::from_utf8_lossy(list).matches("xmlUrl").count();
        let mut imported = Imported::default();
        if shows > 0 {
            if listener.follows {
                imported.already = 1;
            } else {
                imported.added = 1;
            }
            listener.follows = true;
            imported.left_out = u32::try_from(shows - 1).unwrap_or(u32::MAX);
        }
        Ok(imported)
    }

    /// What to hand back for more is the place to carry on from, as a
    /// number.
    async fn comments(&self, track: &TrackId, more: Option<&str>) -> Result<Comments> {
        self.track(track).await?;
        let count = self.comment_count(track);
        let from = match more {
            None => 0,
            Some(token) => token
                .parse::<usize>()
                .ok()
                .filter(|from| *from < count)
                .ok_or_else(|| ProviderError::Other("those comments are gone".into()))?,
        };
        let to = count.min(from + Self::COMMENTS_AT_A_TIME);
        Ok(Comments {
            total: (from == 0 && count > 0).then(|| count.to_string()),
            comments: (from..to).map(|at| Self::comment(track, at)).collect(),
            more: (to < count).then(|| to.to_string()),
        })
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        self.track(seed).await?;
        Ok(self
            .tracks
            .iter()
            .filter(|t| &t.id != seed)
            .cloned()
            .collect())
    }
}

/// Checks the rules every provider must follow, panicking with a description
/// of the first one broken.
///
/// `known_track` must be a track the provider can serve without signing in.
///
/// The rules:
/// 1. Every id the provider returns is namespaced with its own provider id.
/// 2. A capability that is not advertised returns `Unsupported` for that
///    capability, rather than some other error or a silent empty result.
/// 3. Asking to play a track from a different provider is `NotFound`.
/// 4. Radio does not hand back the track it was seeded with, and looking a
///    track up returns that track.
/// 5. With the catalogue advertised, an album, artist or playlist that a
///    search finds can be opened, comes back under the id it was asked for,
///    and holds only the provider's own ids.
/// 6. A home or explore page that is advertised opens and holds only the
///    provider's own ids.
/// 7. What needs an account (the library, rating, playlist editing,
///    making and deleting playlists, saying what was played) says
///    [`ProviderError::AuthRequired`] while nobody is signed in, rather
///    than failing some other way or answering as if for nobody.
/// 8. Whatever the provider says it needs from the computer
///    ([`Provider::requirements`]) can be shown to a user as it is: see
///    [`check_requirements`]. A provider that needs nothing says nothing,
///    which passes.
/// 9. Every browser the provider offers to read a sign-in out of
///    ([`Provider::sign_in_browsers`]) has a name to show and an id of
///    its own, only a provider that can be signed in to offers any, and
///    a browser it did not offer is refused, with nobody signed in as a
///    result.
/// 10. Search suggestions that are advertised answer a partly typed search,
///     each with a search to run and something to show for it, and offer
///     nothing for a search that is only spaces.
/// 11. With moods and genres advertised, the list of them opens and holds
///     at least one, and nothing else; each has a name and the provider's
///     own id. The first one opens to a page with a title that holds only
///     the provider's own ids, and with the catalogue advertised a playlist
///     on that page opens. One with another provider's id is `NotFound`.
/// 12. Lyrics that are advertised can be asked for: a track that has none
///     is `Ok(None)`, not an error.
/// 13. With comments advertised, the comments of a known track can be
///     read (there may be none), each has an id, an author and words, and
///     what an answer gives for more brings further comments and none of
///     the same again. Another provider's track is `NotFound`.
/// 14. With podcasts advertised, a search for podcasts and one for
///     episodes work, a podcast that is found opens under the id it was
///     asked for, and its episodes are the provider's own.
/// 15. Only a provider that advertises a player of its own answers with a
///     session, and a session can be stopped before it has played.
/// 16. What it says of itself without being asked anything holds
///     together: a choice it did not offer ([`Credentials::Choice`]) is
///     refused by one that is signed in to by picking, a password it
///     does not ask for is not one it keeps, no part of the library is
///     listed twice, and what it calls its categories is a word or two
///     of plain text.
/// 17. With following advertised, a podcast that a search finds can be
///     followed and let go of, twice over without an error; it says which
///     it is wherever it is opened, and a library with podcasts lists it
///     exactly while it is followed. A provider with accounts may say
///     `AuthRequired` while nobody is signed in.
/// 18. With positions advertised, the place in a known track can be
///     asked for and noted. The place noted in an episode that a search
///     led to comes back to the second, and is gone once the episode was
///     heard to its end.
/// 19. With importing advertised, a document that is no list of shows is
///     refused in words, and a list of none follows nothing.
/// 20. What the provider has the search field say
///     ([`Provider::search_hint`]) is one line of words.
///
/// Nobody must be signed in when this is called. [`check_account`] has the
/// rules for a provider that can be signed in to, and
/// [`check_members_only`] stands in for this for one that has nothing to
/// offer until someone is.
pub async fn check_conformance(provider: &dyn Provider, known_track: &TrackId) {
    check_browsing(provider, known_track).await;
    check_signed_out(provider, known_track).await;
    check_track_extras(provider, known_track).await;
    check_surroundings(provider).await;
    check_playing(provider, known_track).await;
}

/// The rules of [`check_conformance`] for a source that has no tracks of
/// its own: one that lists what others play, as the source of what was
/// saved for offline does. Everything holds for it but what needs a track
/// of the provider's own: it plays nothing (any track is `NotFound`,
/// under its own id or another's), and rule 4 has nothing to look up.
///
/// Call it while the provider lists nothing. What it lists carries the
/// ids of the providers that play it, and rule 1 is about a provider's
/// own; whoever writes such a provider checks what it lists by hand.
pub async fn check_trackless(provider: &dyn Provider) {
    let nothing = TrackId::new(provider.id().clone(), "nothing").expect("static id is valid");
    check_browsing(provider, &nothing).await;
    check_signed_out(provider, &nothing).await;
    check_track_extras(provider, &nothing).await;
    check_surroundings(provider).await;
    let foreign: TrackId = "someone-else:nothing".parse().expect("static id is valid");
    for track in [&nothing, &foreign] {
        match provider.playback(track, &ResolveOptions::default()).await {
            Err(ProviderError::NotFound(_)) => {}
            other => panic!("a source with no tracks plays nothing, but said {other:?}"),
        }
    }
}

/// The rules of [`check_conformance`] for a service that answers nobody
/// but its own members, such as a server someone runs at home. What such
/// a provider advertises has to work once `credentials`, which must be
/// good, have signed in; until then every call that would ask the service
/// says [`ProviderError::AuthRequired`].
///
/// Nobody must be signed in when this is called, and nobody is afterwards.
pub async fn check_members_only(
    provider: &dyn Provider,
    credentials: Credentials,
    known_track: &TrackId,
) {
    let caps = provider.capabilities();
    assert!(
        caps.has(Capability::Auth),
        "check_members_only is for providers that advertise signing in"
    );
    check_signed_out(provider, known_track).await;
    check_surroundings(provider).await;
    let while_out = [
        (
            Capability::Search,
            provider.search(&SearchQuery::new("a")).await.map(|_| ()),
        ),
        (Capability::Home, provider.home().await.map(|_| ())),
        (
            Capability::TrackInfo,
            provider.track(known_track).await.map(|_| ()),
        ),
        (
            Capability::Radio,
            provider.radio(known_track).await.map(|_| ()),
        ),
        (
            Capability::Lyrics,
            provider.lyrics(known_track).await.map(|_| ()),
        ),
    ];
    for (capability, result) in while_out {
        assert!(
            !caps.has(capability) || matches!(result, Err(ProviderError::AuthRequired)),
            "{capability:?} with nobody signed in must be AuthRequired, got {result:?}"
        );
    }
    let played = provider
        .playback(known_track, &ResolveOptions::default())
        .await;
    assert!(
        matches!(played, Err(ProviderError::AuthRequired)),
        "playing with nobody signed in must be AuthRequired, got {played:?}"
    );

    provider
        .sign_in(credentials)
        .await
        .expect("good credentials sign in");
    check_browsing(provider, known_track).await;
    check_track_extras(provider, known_track).await;
    check_playing(provider, known_track).await;
    provider.sign_out().await.expect("signing out works");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
}

/// The part of [`check_conformance`] about what can be looked through.
async fn check_browsing(provider: &dyn Provider, known_track: &TrackId) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    assert_eq!(
        known_track.provider(),
        &id,
        "known_track must belong to the provider under test"
    );

    // The window offers a sign-in by what is listed here: a provider
    // that can be signed in to and lists nothing could not be.
    assert_eq!(
        caps.has(Capability::Auth),
        !provider.sign_in_methods().is_empty(),
        "a provider lists its ways to sign in exactly when it advertises Auth"
    );

    if caps.has(Capability::Search) {
        let results = provider
            .search(&SearchQuery::new("a"))
            .await
            .expect("search is advertised, so it must work");
        for track in results.tracks() {
            assert_eq!(
                track.id.provider(),
                &id,
                "search returned a foreign id: {}",
                track.id
            );
        }
    } else {
        assert_unsupported(
            provider.search(&SearchQuery::new("a")).await,
            Capability::Search,
        );
    }

    if caps.has(Capability::SearchSuggestions) {
        let suggestions = provider
            .search_suggestions("a")
            .await
            .expect("search suggestions are advertised, so they must work");
        for suggestion in &suggestions {
            assert!(
                !suggestion.query.trim().is_empty(),
                "a suggestion has no search to run: {suggestion:?}"
            );
            assert!(
                !suggestion.text().trim().is_empty(),
                "a suggestion has nothing to show: {suggestion:?}"
            );
        }
        let for_nothing = provider
            .search_suggestions("  ")
            .await
            .expect("nothing typed is not an error");
        assert!(
            for_nothing.is_empty(),
            "nothing typed must suggest nothing, got {for_nothing:?}"
        );
    } else {
        assert_unsupported(
            provider.search_suggestions("a").await,
            Capability::SearchSuggestions,
        );
    }

    if caps.has(Capability::Radio) {
        let tracks = provider
            .radio(known_track)
            .await
            .expect("radio is advertised");
        for track in &tracks {
            assert_eq!(
                track.id.provider(),
                &id,
                "radio returned a foreign id: {}",
                track.id
            );
            assert_ne!(&track.id, known_track, "radio returned its own seed");
        }
    } else {
        assert_unsupported(provider.radio(known_track).await, Capability::Radio);
    }

    if caps.has(Capability::TrackInfo) {
        let track = provider
            .track(known_track)
            .await
            .expect("track lookup is advertised");
        assert_eq!(
            &track.id, known_track,
            "looking a track up returned a different one"
        );
    } else {
        assert_unsupported(provider.track(known_track).await, Capability::TrackInfo);
    }

    check_catalog(provider).await;
    // Not from inside that: a provider with podcasts and no catalogue
    // pages is held to its podcasts too.
    check_podcasts(provider).await;

    for (capability, page) in [
        (Capability::Home, provider.home().await),
        (Capability::Explore, provider.explore().await),
    ] {
        if caps.has(capability) {
            let page = page.unwrap_or_else(|error| panic!("{capability:?} is advertised: {error}"));
            for shelf in &page.shelves {
                assert_own(&id, &shelf.items, "a page of suggestions");
            }
        } else {
            assert_unsupported(page, capability);
        }
    }

    check_moods(provider).await;
}

/// Checks that a section of the library read in parts begins with what
/// `library` gives, that what goes on after a part is something else, and
/// that what no part gave is refused.
async fn check_library_parts(provider: &dyn Provider, section: LibrarySection, begins: Vec<Item>) {
    let mut part = provider
        .library_part(section, None)
        .await
        .expect("a section opens in parts too");
    assert_eq!(part.items, begins, "{section:?} begins as it does whole");
    for _ in 0..3 {
        let Some(more) = part.more.take() else {
            break;
        };
        let next = provider
            .library_part(section, Some(&more))
            .await
            .expect("what a part gave leads on");
        assert_own(provider.id(), &next.items, "the rest of the library");
        assert_ne!(next.more.as_ref(), Some(&more), "a part leads on, not back");
        assert_ne!(next.items, part.items, "the rest is not the same again");
        part = next;
    }
    let refused = provider.library_part(section, Some("no such part")).await;
    assert!(refused.is_err(), "{section:?} has no part nobody named");
}

/// The part of [`check_conformance`] about what needs an account, while
/// nobody is signed in.
async fn check_signed_out(provider: &dyn Provider, known_track: &TrackId) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    if caps.has(Capability::Auth) {
        assert_eq!(
            provider.auth_state().await,
            AuthState::SignedOut,
            "the suite starts with nobody signed in"
        );
    }
    let playlist = PlaylistId::new(id.clone(), "anything").expect("static id is valid");
    let tracks = std::slice::from_ref(known_track);
    let needs_account = [
        (
            Capability::Library,
            provider
                .library(LibrarySection::Playlists)
                .await
                .map(|_| ()),
        ),
        (
            Capability::History,
            provider.library(LibrarySection::History).await.map(|_| ()),
        ),
        (
            Capability::Uploads,
            provider.library(LibrarySection::Uploads).await.map(|_| ()),
        ),
        (
            Capability::Rating,
            provider.rate(known_track, LikeStatus::Liked).await,
        ),
        (
            Capability::PlaylistEditing,
            provider.playlist_add(&playlist, tracks).await,
        ),
        (
            Capability::PlaylistEditing,
            provider.playlist_remove(&playlist, tracks).await,
        ),
        (
            Capability::PlaylistEditing,
            provider
                .playlist_create(&NewPlaylist {
                    title: "Anything".into(),
                    ..NewPlaylist::default()
                })
                .await
                .map(|_| ()),
        ),
        (
            Capability::PlaylistEditing,
            provider
                .playlist_edit(&playlist, Some("Anything else"), None)
                .await,
        ),
        (
            Capability::PlaylistEditing,
            provider.playlist_delete(&playlist).await,
        ),
        (
            Capability::PlayReporting,
            provider.report_played(known_track).await,
        ),
    ];
    for (capability, result) in needs_account {
        if !caps.has(capability) {
            // A provider with a library but no history, or no uploads,
            // still refuses that part, in its own way.
            let part = matches!(capability, Capability::History | Capability::Uploads);
            if !part || !caps.has(Capability::Library) {
                assert_unsupported(result, capability);
            }
        } else if caps.has(Capability::Auth) {
            assert!(
                matches!(result, Err(ProviderError::AuthRequired)),
                "{capability:?} with nobody signed in must be AuthRequired, got {result:?}"
            );
        }
    }
    if caps.has(Capability::Library) && caps.has(Capability::Podcasts) && caps.has(Capability::Auth)
    {
        let saved = provider.library(LibrarySection::Podcasts).await;
        assert!(
            matches!(saved, Err(ProviderError::AuthRequired)),
            "the saved podcasts with nobody signed in must be AuthRequired, got {saved:?}"
        );
    }
}

/// The part of [`check_conformance`] about the words that go with a track.
async fn check_track_extras(provider: &dyn Provider, known_track: &TrackId) {
    if provider.capabilities().has(Capability::Lyrics) {
        // Having none is an answer; refusing to say is not.
        if let Err(error) = provider.lyrics(known_track).await {
            panic!("lyrics are advertised, but asking for them failed: {error:?}");
        }
    } else {
        assert_unsupported(provider.lyrics(known_track).await, Capability::Lyrics);
    }
    check_comments(provider, known_track).await;
    check_listening(provider, known_track).await;
}

/// The part of [`check_conformance`] about the computer the provider runs
/// on and the ways to sign in to it. Nobody is signed in.
async fn check_surroundings(provider: &dyn Provider) {
    let caps = provider.capabilities();
    if !caps.has(Capability::Auth) {
        assert_unsupported(provider.sign_out().await, Capability::Auth);
    }

    check_requirements(&provider.requirements().await);

    let browsers = provider.sign_in_browsers().await;
    assert!(
        browsers.is_empty() || caps.has(Capability::Auth),
        "only a provider that can be signed in to offers browsers to sign in from"
    );
    for (index, browser) in browsers.iter().enumerate() {
        assert!(
            !browser.id.trim().is_empty() && !browser.name.trim().is_empty(),
            "a browser has an id and a name: {browser:?}"
        );
        assert!(
            browsers[..index].iter().all(|other| other.id != browser.id),
            "two browsers share the id {}",
            browser.id
        );
    }
    if caps.has(Capability::Auth) {
        let unknown = Credentials::Browser("a-browser-nobody-offered".to_owned());
        assert!(
            provider.sign_in(unknown).await.is_err(),
            "a browser the provider did not offer is refused"
        );
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    }
    check_what_it_says_of_itself(provider).await;
}

/// Rule 16 of [`check_conformance`]: what the window draws from without
/// asking the service. Nobody is signed in.
async fn check_what_it_says_of_itself(provider: &dyn Provider) {
    let methods = provider.sign_in_methods();
    // Looking for what there is to pick is not tried here: a look may
    // be a search of the network.
    if methods.contains(&SignInMethod::Pick) {
        let unknown = Credentials::Choice("a-choice-nobody-offered".to_owned());
        assert!(
            provider.sign_in(unknown).await.is_err(),
            "a choice the provider did not offer is refused"
        );
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    }
    let server = provider.server_sign_in();
    assert!(
        !(server.password == Needed::Unused && server.password_kept),
        "a password that is not asked for cannot be one that is kept"
    );

    let sections = provider.library_sections();
    for (index, section) in sections.iter().enumerate() {
        assert!(
            !sections[..index].contains(section),
            "{section:?} is listed twice among the parts of the library"
        );
    }

    if let Some(name) = provider.categories_name() {
        assert!(
            !name.trim().is_empty()
                && name.chars().count() <= 40
                && !name.chars().any(char::is_control),
            "what the categories are called is a word or two of plain text: {name:?}"
        );
    }
}

/// The part of [`check_conformance`] about playing.
async fn check_playing(provider: &dyn Provider, known_track: &TrackId) {
    let playback = provider
        .playback(known_track, &ResolveOptions::default())
        .await
        .expect("a known track must be playable");
    if let Playback::Session(session) = playback {
        assert!(
            provider.capabilities().has(Capability::OwnPlayer),
            "a provider that plays in a player of its own says so with OwnPlayer: \
             the core asks others for tracks ahead of time"
        );
        // Which is how the core lets go of one it has no more use for,
        // played or not.
        session
            .command(SessionCommand::Stop)
            .await
            .expect("a session can be stopped before it has played");
    }

    let foreign = TrackId::new(
        ProviderId::new("someone-else").expect("static id is valid"),
        known_track.raw(),
    )
    .expect("static id is valid");
    match provider
        .playback(&foreign, &ResolveOptions::default())
        .await
    {
        Err(ProviderError::NotFound(_)) => {}
        other => panic!("playing a foreign track must be NotFound, got {other:?}"),
    }
}

/// The rules for what a provider, or a stream resolver, says it needs
/// from the computer. They hold whatever the computer has, so a test can
/// apply them to the answer for a program that is there, one that is
/// missing and one that is too old.
///
/// 1. Every requirement has a name and says what it is for, and no two
///    share a name.
/// 2. One that is not met says how to get it or put it right.
/// 3. One that is missing has no version and no place.
/// 4. A version, a note or a place that is given is not empty.
pub fn check_requirements(requirements: &[Requirement]) {
    let mut names = std::collections::BTreeSet::new();
    for requirement in requirements {
        let name = requirement.name.as_str();
        assert!(!name.trim().is_empty(), "a requirement has no name");
        assert!(names.insert(name), "two requirements are called {name}");
        assert!(
            !requirement.purpose.trim().is_empty(),
            "{name} does not say what it is for"
        );
        if !requirement.is_met() {
            assert!(
                !requirement.advice.trim().is_empty(),
                "{name} is not met and does not say how to get it"
            );
        }
        if requirement.state == RequirementState::Missing {
            assert_eq!(
                requirement.version, None,
                "{name} is missing with a version"
            );
            assert_eq!(requirement.location, None, "{name} is missing with a place");
        }
        for given in [&requirement.version, &requirement.note] {
            assert!(
                given.as_ref().is_none_or(|text| !text.trim().is_empty()),
                "{name} gives an empty version or note"
            );
        }
        assert!(
            requirement
                .location
                .as_ref()
                .is_none_or(|place| !place.as_os_str().is_empty()),
            "{name} gives an empty place"
        );
    }
}

/// The provider an item says it is from.
fn provider_of(item: &Item) -> &ProviderId {
    match item {
        Item::Track(track) => track.id.provider(),
        Item::Album(album) => album.id.provider(),
        Item::Artist(artist) => artist.id.provider(),
        Item::Playlist(playlist) => playlist.id.provider(),
        Item::Category(category) => category.id.provider(),
        Item::Podcast(podcast) => podcast.id.provider(),
        Item::Episode(episode) => episode.track.id.provider(),
    }
}

/// Fails unless every item is the provider's own.
fn assert_own(id: &ProviderId, items: &[Item], what: &str) {
    for item in items {
        assert_eq!(provider_of(item), id, "{what} holds a foreign id");
    }
}

/// Rule 13 of [`check_conformance`]: comments.
async fn check_comments(provider: &dyn Provider, known_track: &TrackId) {
    if !provider.capabilities().has(Capability::Comments) {
        assert_unsupported(
            provider.comments(known_track, None).await,
            Capability::Comments,
        );
        return;
    }
    let first = provider
        .comments(known_track, None)
        .await
        .expect("comments are advertised, so a known track's can be read");
    let whole = |comments: &azmusic_model::Comments| {
        for comment in &comments.comments {
            assert!(!comment.id.trim().is_empty(), "a comment has no id");
            assert!(!comment.author.trim().is_empty(), "a comment has no author");
            assert!(!comment.text.trim().is_empty(), "a comment has no words");
        }
    };
    whole(&first);
    if let Some(more) = &first.more {
        assert!(
            !first.comments.is_empty(),
            "an answer with no comments offers more"
        );
        let next = provider
            .comments(known_track, Some(more))
            .await
            .expect("what an answer gives for more can be asked with");
        whole(&next);
        assert!(!next.comments.is_empty(), "more comments held none");
        for comment in &next.comments {
            assert!(
                first.comments.iter().all(|seen| seen.id != comment.id),
                "more comments repeated {}",
                comment.id
            );
        }
    }
    let foreign = TrackId::new(
        ProviderId::new("someone-else").expect("static id is valid"),
        known_track.raw(),
    )
    .expect("static id is valid");
    match provider.comments(&foreign, None).await {
        Err(ProviderError::NotFound(_)) => {}
        other => panic!("comments on a foreign track must be NotFound, got {other:?}"),
    }
}

/// Rule 11 of [`check_conformance`]: the moods and genres.
async fn check_moods(provider: &dyn Provider) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    let anything = CategoryId::new(id.clone(), "anything").expect("static id is valid");
    if !caps.has(Capability::Moods) {
        assert_unsupported(provider.moods().await, Capability::Moods);
        assert_unsupported(provider.category(&anything).await, Capability::Moods);
        return;
    }
    let list = provider
        .moods()
        .await
        .expect("moods and genres are advertised, so the list must open");
    let mut categories = Vec::new();
    for shelf in &list.shelves {
        assert_own(&id, &shelf.items, "the moods and genres");
        for item in &shelf.items {
            let Item::Category(category) = item else {
                panic!("the moods and genres hold something that is not one: {item:?}");
            };
            assert!(
                !category.title.trim().is_empty(),
                "the mood or genre {} has no name",
                category.id
            );
            assert!(
                category.color.is_none_or(|color| color <= 0xFFFFFF),
                "the colour of {} is not 0xRRGGBB",
                category.id
            );
            categories.push(category);
        }
    }
    let first = categories
        .first()
        .expect("moods and genres are advertised, so there must be one");
    let page = provider
        .category(&first.id)
        .await
        .expect("a mood or genre that is listed opens");
    assert!(
        !page.title.trim().is_empty(),
        "the page of a mood or genre has no title"
    );
    for shelf in &page.shelves {
        assert_own(&id, &shelf.items, "the page of a mood or genre");
    }
    let playlist = page
        .shelves
        .iter()
        .flat_map(|shelf| &shelf.items)
        .find_map(|item| match item {
            Item::Playlist(playlist) => Some(&playlist.id),
            _ => None,
        });
    if let Some(wanted) = playlist
        && caps.has(Capability::Catalog)
    {
        let (playlist, _) = provider
            .playlist(wanted)
            .await
            .expect("a playlist under a mood or genre opens");
        assert_eq!(&playlist.id, wanted, "a different playlist came back");
    }

    let foreign = CategoryId::new(
        ProviderId::new("someone-else").expect("static id is valid"),
        first.id.raw(),
    )
    .expect("static id is valid");
    match provider.category(&foreign).await {
        Err(ProviderError::NotFound(_)) => {}
        other => panic!("a foreign mood or genre must be NotFound, got {other:?}"),
    }
}

/// The rules for a provider that can be signed in to, checked by signing
/// in with `credentials`, which must be good. Nobody must be signed in
/// when this is called, and nobody is afterwards.
///
/// 1. Signing in says whose account it is, and [`Provider::auth_state`]
///    agrees until signing out.
/// 2. Every advertised part of the library that the provider lists
///    ([`Provider::library_sections`]) opens and holds only the
///    provider's own ids: the saved podcasts and the uploads too, where
///    the provider has them.
/// 3. A track that is liked is among the liked tracks, and is not once its
///    rating is cleared, nor once it is disliked instead.
/// 4. A track added to a playlist the account may edit is on it, and is
///    not once it is removed. Skipped when the library has no such
///    playlist.
/// 5. A playlist that is made comes back with the title it was given,
///    trimmed, as one the account may edit, opens with the tracks it was
///    made with and is among the library's playlists; it shows a new
///    title once renamed; and it is gone from the library once deleted. A
///    title of nothing but spaces makes no playlist.
/// 6. Saying that a track was played is taken.
/// 7. With following advertised, a podcast that a search finds is
///    followed and let go of, as rule 16 of [`check_conformance`] has it.
pub async fn check_account(
    provider: &dyn Provider,
    credentials: Credentials,
    known_track: &TrackId,
) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    assert!(
        caps.has(Capability::Auth),
        "check_account is for providers that advertise signing in"
    );
    let account = provider
        .sign_in(credentials)
        .await
        .expect("good credentials sign in");
    assert!(!account.name.trim().is_empty(), "an account has a name");
    assert_eq!(provider.auth_state().await, AuthState::SignedIn(account));

    let mut advertised = Vec::new();
    if caps.has(Capability::Library) {
        advertised.extend([
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Liked,
        ]);
    }
    if caps.has(Capability::History) {
        advertised.push(LibrarySection::History);
    }
    if caps.has(Capability::Library) && caps.has(Capability::Podcasts) {
        advertised.push(LibrarySection::Podcasts);
    }
    if caps.has(Capability::Uploads) {
        advertised.push(LibrarySection::Uploads);
    }
    // The parts the window shows: the ones the provider lists, as far
    // as it advertises them.
    let sections = provider
        .library_sections()
        .into_iter()
        .filter(|section| advertised.contains(section));
    for section in sections {
        let items = provider
            .library(section)
            .await
            .unwrap_or_else(|error| panic!("{section:?} of the library opens: {error}"));
        assert_own(&id, &items, "the library");
        check_library_parts(provider, section, items).await;
    }

    let liked = |items: Vec<Item>| {
        items
            .iter()
            .any(|item| matches!(item, Item::Track(track) if &track.id == known_track))
    };
    if caps.has(Capability::Rating) && caps.has(Capability::Library) {
        provider
            .rate(known_track, LikeStatus::Liked)
            .await
            .expect("rating is advertised");
        let now = provider
            .library(LibrarySection::Liked)
            .await
            .expect("opens");
        assert!(liked(now), "a liked track is among the liked tracks");
        provider
            .rate(known_track, LikeStatus::Indifferent)
            .await
            .expect("a rating can be cleared");
        let now = provider
            .library(LibrarySection::Liked)
            .await
            .expect("opens");
        assert!(!liked(now), "a track whose rating was cleared is not liked");

        // A dislike takes the place of a like: the two exclude each other.
        provider
            .rate(known_track, LikeStatus::Liked)
            .await
            .expect("rating is advertised");
        provider
            .rate(known_track, LikeStatus::Disliked)
            .await
            .expect("disliking is rating");
        let now = provider
            .library(LibrarySection::Liked)
            .await
            .expect("opens");
        assert!(
            !liked(now),
            "a disliked track is not among the liked tracks"
        );
        provider
            .rate(known_track, LikeStatus::Indifferent)
            .await
            .expect("a dislike can be taken back");
    }

    if caps.has(Capability::PlaylistEditing) && caps.has(Capability::Library) {
        let playlists = provider
            .library(LibrarySection::Playlists)
            .await
            .expect("opens");
        let mut editable = None;
        for item in playlists {
            let Item::Playlist(listed) = item else {
                continue;
            };
            let (playlist, _) = provider.playlist(&listed.id).await.expect("it opens");
            if playlist.editable {
                editable = Some(playlist.id);
                break;
            }
        }
        if let Some(playlist) = editable {
            let holds = |tracks: Vec<Track>| tracks.iter().any(|track| &track.id == known_track);
            let tracks = std::slice::from_ref(known_track);
            // Start from a playlist without the track, whatever was there.
            if holds(provider.playlist(&playlist).await.expect("opens").1) {
                provider
                    .playlist_remove(&playlist, tracks)
                    .await
                    .expect("removing is advertised");
            }
            provider
                .playlist_add(&playlist, tracks)
                .await
                .expect("adding is advertised");
            assert!(
                holds(provider.playlist(&playlist).await.expect("opens").1),
                "a track that was added is on the playlist"
            );
            provider
                .playlist_remove(&playlist, tracks)
                .await
                .expect("removing is advertised");
            assert!(
                !holds(provider.playlist(&playlist).await.expect("opens").1),
                "a track that was removed is not on the playlist"
            );
        }
    }

    if caps.has(Capability::PlaylistEditing) {
        let nameless = NewPlaylist {
            title: "   ".into(),
            ..NewPlaylist::default()
        };
        assert!(
            provider.playlist_create(&nameless).await.is_err(),
            "a playlist needs a title"
        );
        let made = provider
            .playlist_create(&NewPlaylist {
                title: "  Made by the suite ".into(),
                description: "For a test.".into(),
                privacy: PlaylistPrivacy::Private,
                tracks: vec![known_track.clone()],
            })
            .await
            .expect("making a playlist is part of editing them");
        assert_eq!(made.id.provider(), &id, "a new playlist has a foreign id");
        assert_eq!(made.title, "Made by the suite", "the title is trimmed");
        assert!(made.editable, "a playlist the account made is its to edit");
        let listed = |items: Vec<Item>| {
            items.into_iter().find_map(|item| match item {
                Item::Playlist(playlist) if playlist.id == made.id => Some(playlist.title),
                _ => None,
            })
        };
        if caps.has(Capability::Catalog) {
            let (opened, tracks) = provider.playlist(&made.id).await.expect("it opens");
            assert_eq!(opened.title, made.title);
            assert!(
                tracks.iter().any(|track| &track.id == known_track),
                "a playlist starts with the tracks it was made with"
            );
        }
        if caps.has(Capability::Library) {
            let now = provider
                .library(LibrarySection::Playlists)
                .await
                .expect("opens");
            assert_eq!(
                listed(now).as_deref(),
                Some("Made by the suite"),
                "a new playlist is in the library"
            );
        }
        provider
            .playlist_edit(&made.id, Some(" Renamed by the suite "), None)
            .await
            .expect("renaming is part of editing");
        if caps.has(Capability::Library) {
            let now = provider
                .library(LibrarySection::Playlists)
                .await
                .expect("opens");
            assert_eq!(
                listed(now).as_deref(),
                Some("Renamed by the suite"),
                "a renamed playlist shows its new title"
            );
        }
        assert!(
            provider
                .playlist_edit(&made.id, Some("  "), None)
                .await
                .is_err(),
            "a playlist cannot be renamed to nothing"
        );
        provider
            .playlist_delete(&made.id)
            .await
            .expect("deleting is part of editing");
        if caps.has(Capability::Library) {
            let now = provider
                .library(LibrarySection::Playlists)
                .await
                .expect("opens");
            assert_eq!(listed(now), None, "a deleted playlist is gone");
        }
    }

    if caps.has(Capability::PlayReporting) {
        provider
            .report_played(known_track)
            .await
            .expect("saying what was played is advertised");
    }

    if caps.has(Capability::Subscriptions) && caps.has(Capability::Search) {
        let shows = SearchQuery {
            text: "a".into(),
            filter: Some(SearchFilter::Podcasts),
        };
        let found = provider.search(&shows).await.expect("a search");
        let found = found.shelves.into_iter().flat_map(|shelf| shelf.items);
        if let Some(Item::Podcast(podcast)) = found
            .into_iter()
            .find(|item| matches!(item, Item::Podcast(_)))
        {
            // Signed in, following has to work.
            check_following(provider, &podcast, false).await;
        }
    }

    provider.sign_out().await.expect("signing out works");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    if caps.has(Capability::Library) {
        assert!(matches!(
            provider.library(LibrarySection::Playlists).await,
            Err(ProviderError::AuthRequired)
        ));
    }
}

/// Rule 5: what a search finds can be opened.
async fn check_catalog(provider: &dyn Provider) {
    let id = provider.id().clone();
    if !provider.capabilities().has(Capability::Catalog) {
        let raw = "anything";
        let album = AlbumId::new(id.clone(), raw).expect("static id is valid");
        assert_unsupported(provider.album(&album).await, Capability::Catalog);
        let artist = ArtistId::new(id.clone(), raw).expect("static id is valid");
        assert_unsupported(provider.artist(&artist).await, Capability::Catalog);
        let playlist = PlaylistId::new(id, raw).expect("static id is valid");
        assert_unsupported(provider.playlist(&playlist).await, Capability::Catalog);
        return;
    }
    let own = |tracks: &[Track], what: &str| {
        for track in tracks {
            assert_eq!(
                track.id.provider(),
                &id,
                "{what} holds a foreign id: {}",
                track.id
            );
        }
    };
    let own_items = |items: &[Item], what: &str| assert_own(&id, items, what);
    for filter in [
        None,
        Some(SearchFilter::Albums),
        Some(SearchFilter::Artists),
        Some(SearchFilter::Playlists),
    ] {
        let query = SearchQuery {
            text: "a".into(),
            filter,
        };
        let results = provider
            .search(&query)
            .await
            .expect("the catalogue is advertised, so every kind of search must work");
        let found: Vec<Item> = results
            .top
            .into_iter()
            .chain(results.shelves.into_iter().flat_map(|shelf| shelf.items))
            .collect();
        own_items(&found, "a search");
        // Opening the first of each kind is enough to show it can be done.
        if let Some(wanted) = found.iter().find_map(|item| match item {
            Item::Album(album) => Some(&album.id),
            _ => None,
        }) {
            let (album, tracks) = provider.album(wanted).await.expect("an album opens");
            assert_eq!(&album.id, wanted, "a different album came back");
            own(&tracks, "an album");
        }
        if let Some(wanted) = found.iter().find_map(|item| match item {
            Item::Artist(artist) => Some(&artist.id),
            _ => None,
        }) {
            let (artist, page) = provider.artist(wanted).await.expect("an artist opens");
            assert_eq!(&artist.id, wanted, "a different artist came back");
            for shelf in &page.shelves {
                own_items(&shelf.items, "an artist's page");
            }
        }
        if let Some(wanted) = found.iter().find_map(|item| match item {
            Item::Playlist(playlist) => Some(&playlist.id),
            _ => None,
        }) {
            let (playlist, tracks) = provider.playlist(wanted).await.expect("a playlist opens");
            assert_eq!(&playlist.id, wanted, "a different playlist came back");
            own(&tracks, "a playlist");
        }
    }
}

/// Rule 14 of [`check_conformance`]: podcasts.
async fn check_podcasts(provider: &dyn Provider) {
    let id = provider.id().clone();
    if !provider.capabilities().has(Capability::Podcasts) {
        let podcast = PodcastId::new(id, "anything").expect("static id is valid");
        assert_unsupported(provider.podcast(&podcast).await, Capability::Podcasts);
        return;
    }
    for filter in [SearchFilter::Podcasts, SearchFilter::Episodes] {
        let query = SearchQuery {
            text: "a".into(),
            filter: Some(filter),
        };
        let results = provider
            .search(&query)
            .await
            .expect("podcasts are advertised, so both searches for them must work");
        let found: Vec<Item> = results
            .top
            .into_iter()
            .chain(results.shelves.into_iter().flat_map(|shelf| shelf.items))
            .collect();
        assert_own(&id, &found, "a search for podcasts");
        if let Some(wanted) = found.iter().find_map(|item| match item {
            Item::Podcast(podcast) => Some(&podcast.id),
            _ => None,
        }) {
            let (podcast, episodes) = provider.podcast(wanted).await.expect("a podcast opens");
            assert_eq!(&podcast.id, wanted, "a different podcast came back");
            for episode in &episodes {
                assert_eq!(
                    episode.track.id.provider(),
                    &id,
                    "a podcast holds a foreign id: {}",
                    episode.track.id
                );
            }
            if filter == SearchFilter::Podcasts {
                check_following(provider, &podcast, true).await;
                if let Some(episode) = episodes.first() {
                    check_place_in(provider, &episode.track.id).await;
                }
            }
        }
    }
}

/// Rule 17 of [`check_conformance`]: following a podcast. With
/// `may_refuse`, a provider with accounts may say that it needs one.
async fn check_following(provider: &dyn Provider, podcast: &Podcast, may_refuse: bool) {
    let caps = provider.capabilities();
    if !caps.has(Capability::Subscriptions) {
        assert_unsupported(
            provider.set_subscribed(&podcast.id, true).await,
            Capability::Subscriptions,
        );
        return;
    }
    let listed = || async {
        let lists = caps.has(Capability::Library);
        match provider.library(LibrarySection::Podcasts).await {
            Ok(items) if lists => Some(
                items
                    .iter()
                    .any(|item| matches!(item, Item::Podcast(other) if other.id == podcast.id)),
            ),
            _ => None,
        }
    };
    // Away from how it stands and back, so that it is left as it was.
    for on in [!podcast.subscribed, !podcast.subscribed, podcast.subscribed] {
        match provider.set_subscribed(&podcast.id, on).await {
            Ok(()) => {}
            Err(ProviderError::AuthRequired) if may_refuse && caps.has(Capability::Auth) => return,
            Err(error) => panic!("following is advertised, but saying {on} failed: {error}"),
        }
        let (now, _) = provider.podcast(&podcast.id).await.expect("it still opens");
        assert_eq!(now.subscribed, on, "the podcast does not say how it stands");
        if let Some(listed) = listed().await {
            assert_eq!(listed, on, "the library lists exactly what is followed");
        }
    }
    let foreign: PodcastId = "someone-else:anything".parse().expect("static id is valid");
    let gone = provider.set_subscribed(&foreign, true).await;
    assert!(
        matches!(gone, Err(ProviderError::NotFound(_))),
        "another provider's podcast cannot be followed here, but it said {gone:?}"
    );
}

/// The half of rule 17 of [`check_conformance`] that is about an episode:
/// its place comes back as it was noted.
async fn check_place_in(provider: &dyn Provider, episode: &TrackId) {
    let caps = provider.capabilities();
    if !caps.has(Capability::Positions) {
        return;
    }
    let needs_account =
        |error: &ProviderError| caps.has(Capability::Auth) && *error == ProviderError::AuthRequired;
    let place = Duration::from_secs(90);
    for heard in [Listened::SoFar(place), Listened::LeftAt(place + place)] {
        match provider.note_position(episode, heard).await {
            Ok(()) => {}
            Err(error) if needs_account(&error) => return,
            Err(error) => panic!("positions are advertised, but noting one failed: {error}"),
        }
        let (Listened::SoFar(wanted) | Listened::LeftAt(wanted)) = heard else {
            unreachable!("only places are noted here");
        };
        let now = provider.resume_at(episode).await.expect("a place");
        assert_eq!(
            now.map(|place| place.as_secs()),
            Some(wanted.as_secs()),
            "the place noted in an episode is the place it goes on from"
        );
    }
    provider
        .note_position(episode, Listened::ToTheEnd)
        .await
        .expect("an end is noted");
    let now = provider.resume_at(episode).await.expect("an answer");
    assert_eq!(now, None, "an episode heard to its end begins again");
}

/// Rules 17 to 19 of [`check_conformance`], as far as they need no
/// podcast: the place in a known track, a list of shows to follow, and
/// what the search field says.
async fn check_listening(provider: &dyn Provider, known_track: &TrackId) {
    let caps = provider.capabilities();
    let needs_account =
        |error: &ProviderError| caps.has(Capability::Auth) && *error == ProviderError::AuthRequired;
    if caps.has(Capability::Positions) {
        match provider.resume_at(known_track).await {
            Ok(_) => {}
            Err(error) if needs_account(&error) => {}
            Err(error) => panic!("positions are advertised, but asking for one failed: {error}"),
        }
        let left = Listened::LeftAt(Duration::from_secs(7));
        match provider.note_position(known_track, left).await {
            Ok(()) => {}
            Err(error) if needs_account(&error) => {}
            Err(error) => panic!("positions are advertised, but noting one failed: {error}"),
        }
    } else {
        assert_unsupported(provider.resume_at(known_track).await, Capability::Positions);
        assert_unsupported(
            provider
                .note_position(known_track, Listened::ToTheEnd)
                .await,
            Capability::Positions,
        );
    }

    if caps.has(Capability::SubscriptionImport) {
        match provider.import_subscriptions(b"<html></html>").await {
            Err(ProviderError::Unsupported(_)) | Ok(_) => {
                panic!("a document that is no list of shows must be refused in words")
            }
            Err(_) => {}
        }
        let none = b"<?xml version=\"1.0\"?><opml version=\"2.0\"><body></body></opml>";
        match provider.import_subscriptions(none).await {
            Ok(imported) => assert_eq!(imported, Imported::default(), "a list of no shows"),
            Err(error) if needs_account(&error) => {}
            Err(error) => panic!("a list of no shows is still a list, but: {error}"),
        }
    } else {
        assert_unsupported(
            provider.import_subscriptions(b"").await,
            Capability::SubscriptionImport,
        );
    }

    if let Some(hint) = provider.search_hint() {
        assert!(
            !hint.trim().is_empty() && hint.chars().count() <= 200,
            "what the search field says is a few words: {hint:?}"
        );
        assert!(
            !hint.chars().any(char::is_control),
            "what the search field says is one line: {hint:?}"
        );
    }
}

fn assert_unsupported<T: std::fmt::Debug>(result: Result<T>, capability: Capability) {
    match result {
        Err(ProviderError::Unsupported(got)) if got == capability => {}
        other => panic!("expected Unsupported({capability:?}), got {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_fake_provider_with_a_player_of_its_own_conforms() {
        let player = FakePlayer::new();
        let provider = FakeProvider::new().with_player(player.clone());
        let known: TrackId = "fake:t1".parse().unwrap();
        check_conformance(&provider, &known).await;
        assert_eq!(
            player.take_commands(),
            [("t1".to_owned(), SessionCommand::Stop)]
        );
    }

    #[tokio::test]
    async fn fake_provider_conforms() {
        let provider = FakeProvider::new();
        let known = provider.tracks()[0].id.clone();
        check_conformance(&provider, &known).await;
        check_account(&provider, FakeProvider::credentials(), &known).await;
    }

    #[tokio::test]
    async fn every_mood_and_genre_leads_to_playlists_that_open() {
        let provider = FakeProvider::new();
        let list = provider.moods().await.unwrap();
        let titles: Vec<_> = list.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Moods & moments", "Genres"]);
        let mut seen = 0;
        for item in list.shelves.iter().flat_map(|shelf| &shelf.items) {
            let Item::Category(category) = item else {
                panic!("a mood or a genre");
            };
            let page = provider.category(&category.id).await.unwrap();
            assert_eq!(page.title, category.title);
            assert_eq!(page.shelves.len(), 2);
            for item in page.shelves.iter().flat_map(|shelf| &shelf.items) {
                let Item::Playlist(listed) = item else {
                    panic!("a playlist");
                };
                let (playlist, tracks) = provider.playlist(&listed.id).await.unwrap();
                assert_eq!(&playlist, listed);
                assert_eq!(tracks.len(), 4);
                seen += 1;
            }
        }
        assert_eq!(seen, CATEGORIES.len() * CATEGORY_PLAYLISTS.len());

        let unknown = CategoryId::new(provider.id().clone(), "polka").unwrap();
        assert!(matches!(
            provider.category(&unknown).await,
            Err(ProviderError::NotFound(_))
        ));
        let unknown = PlaylistId::new(provider.id().clone(), "mood-chill-9").unwrap();
        assert!(matches!(
            provider.playlist(&unknown).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn signing_in_takes_the_right_word_only() {
        let provider = FakeProvider::new();
        let wrong = Credentials::CookieHeader("guess".into());
        assert!(provider.sign_in(wrong).await.is_err());
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        // A copy of the provider is the same service: the account is one.
        let copy = provider.clone();
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        assert!(matches!(copy.auth_state().await, AuthState::SignedIn(_)));
    }

    #[tokio::test]
    async fn an_address_copied_back_signs_in_where_that_is_the_way() {
        let provider = FakeProvider::new().with_pasted_link();
        assert_eq!(provider.sign_in_methods(), [SignInMethod::PastedLink]);
        let page = provider.sign_in_page().await.unwrap();
        assert_eq!(page, FakeProvider::SIGN_IN_PAGE);
        assert!(provider.sign_in_link().await.is_err());

        let wrong = "https://fake-music.invalid/signed-in?code=s3cret";
        let error = provider
            .sign_in(Credentials::Address(wrong.to_owned()))
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("s3cret"), "{error}");
        let right = Credentials::Address(format!(" {}\n", FakeProvider::SIGNED_IN_ADDRESS));
        let account = provider.sign_in(right.clone()).await.unwrap();
        assert_eq!(account.name, FakeProvider::LISTENER);

        // The ordinary made-up service has no such page and takes none.
        let ordinary = FakeProvider::new();
        assert!(ordinary.sign_in_page().await.is_err());
        assert!(ordinary.sign_in(right).await.is_err());
    }

    #[tokio::test]
    async fn a_made_up_browser_signs_in_and_another_says_why_not() {
        let provider = FakeProvider::new();
        let browsers = provider.sign_in_browsers().await;
        let ids: Vec<&str> = browsers.iter().map(|browser| browser.id.as_str()).collect();
        assert_eq!(
            ids,
            [FakeProvider::BROWSER, FakeProvider::BROWSER_SIGNED_OUT]
        );

        let signed_out = Credentials::Browser(FakeProvider::BROWSER_SIGNED_OUT.to_owned());
        let error = provider.sign_in(signed_out).await.unwrap_err();
        assert!(error.to_string().contains("not signed in"), "{error}");
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);

        let signed_in = Credentials::Browser(FakeProvider::BROWSER.to_owned());
        let account = provider.sign_in(signed_in).await.unwrap();
        assert_eq!(account.name, FakeProvider::LISTENER);
    }

    #[tokio::test]
    async fn the_quality_each_stream_was_asked_for_at_is_kept() {
        let provider = FakeProvider::new();
        let track = provider.tracks()[0].id.clone();
        let high = ResolveOptions {
            quality: AudioQuality::High,
            ..ResolveOptions::default()
        };
        provider
            .playback(&track, &ResolveOptions::default())
            .await
            .unwrap();
        // A copy is the same service, and keeps the same record.
        provider.clone().playback(&track, &high).await.unwrap();
        assert_eq!(
            provider.asked(),
            [
                (track.clone(), AudioQuality::Normal),
                (track, AudioQuality::High)
            ]
        );
    }

    /// A folder of a test's own under the system's temporary one, gone
    /// when the test is.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("azmusic-fake-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("files")).expect("a folder to save into");
            Self(path)
        }

        fn target(&self) -> SaveTarget {
            SaveTarget::new(self.0.join("files"), "abc").expect("a plain target")
        }

        /// The names of what is in the folder saves go into.
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(self.0.join("files"))
                .expect("lists")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .into_string()
                        .expect("text")
                })
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn a_track_is_saved_as_audio_and_a_cover_where_it_was_told() {
        let folder = Folder::new("saves");
        let provider = FakeProvider::new();
        let track = provider.tracks()[0].clone();
        let target = folder.target();
        let high = ResolveOptions {
            quality: AudioQuality::High,
            ..ResolveOptions::default()
        };
        let saved = provider.save(&track, &target, &high).await.expect("saves");
        assert_eq!(Some(saved.audio.clone()), target.audio("wav"));
        assert_eq!(saved.cover, target.cover("png"));
        assert!(target.holds(&saved.audio));
        let audio = std::fs::read(&saved.audio).expect("the audio is there");
        assert_eq!(&audio[..4], b"RIFF");
        assert_eq!(&audio[8..12], b"WAVE");
        assert_eq!(audio.len(), 44 + 2000);
        let cover = std::fs::read(saved.cover.expect("a cover")).expect("the cover is there");
        assert_eq!(&cover[1..4], b"PNG");
        assert_eq!(folder.names(), ["abc.cover.png", "abc.wav"]);
        // What was asked is kept apart from the streams asked for.
        assert_eq!(
            provider.saves_asked(),
            [(track.id.clone(), AudioQuality::High)]
        );
        assert!(provider.asked().is_empty());

        // A track of somebody else's is not the fake service's to save.
        let mut foreign = track;
        foreign.id = "someone-else:t1".parse().unwrap();
        assert!(matches!(
            provider.save(&foreign, &target, &high).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn a_save_copies_the_file_every_track_plays_when_there_is_one() {
        let folder = Folder::new("copies");
        let played = folder.0.join("Played.FLAC");
        std::fs::write(&played, b"not really flac").unwrap();
        for url in [
            played.display().to_string(),
            format!("file://{}", played.display()),
        ] {
            let provider = FakeProvider::new().with_stream_url(url);
            let track = provider.tracks()[0].clone();
            let target = folder.target();
            let saved = provider
                .save(&track, &target, &ResolveOptions::default())
                .await
                .expect("saves");
            assert_eq!(Some(saved.audio.clone()), target.audio("flac"));
            assert_eq!(std::fs::read(saved.audio).unwrap(), b"not really flac");
        }
        // An address elsewhere, or a file that is not there, is not
        // fetched: the silence is saved.
        for url in ["https://music.example/a.flac", "/nowhere/at/all.flac"] {
            let provider = FakeProvider::new().with_stream_url(url);
            let track = provider.tracks()[0].clone();
            let saved = provider
                .save(&track, &folder.target(), &ResolveOptions::default())
                .await
                .expect("saves");
            assert_eq!(Some(saved.audio), folder.target().audio("wav"));
        }
    }

    #[tokio::test]
    async fn saving_can_be_made_to_go_wrong_and_to_wait() {
        let folder = Folder::new("wrong");
        let provider = FakeProvider::new();
        let (first, second) = (provider.tracks()[0].clone(), provider.tracks()[1].clone());
        let target = folder.target();
        let options = ResolveOptions::default();

        provider.set_saves(FakeSave::Fails("no connection".into()));
        let failed = provider.save(&first, &target, &options).await;
        assert!(matches!(failed, Err(ProviderError::Other(why)) if why == "no connection"));
        assert!(folder.names().is_empty());

        // One track can go another way than the rest.
        provider.set_save_of(&second.id, FakeSave::Outside);
        let outside = provider.save(&second, &target, &options).await.unwrap();
        assert!(!target.holds(&outside.audio));
        assert!(outside.audio.is_file());

        provider.set_save_of(&second.id, FakeSave::Link);
        let link = provider.save(&second, &target, &options).await.unwrap();
        assert!(target.holds(&link.audio), "the name is right");
        assert!(link.audio.symlink_metadata().unwrap().is_symlink());
        std::fs::remove_file(&link.audio).unwrap();

        provider.set_save_of(&second.id, FakeSave::Empty);
        let empty = provider.save(&second, &target, &options).await.unwrap();
        assert_eq!(empty.audio.metadata().unwrap().len(), 0);
        std::fs::remove_file(&empty.audio).unwrap();

        // A save that waits has something in hand, and leaves nothing
        // when it is given up.
        provider.set_saves(FakeSave::Waits);
        {
            let waiting = provider.save(&first, &target, &options);
            tokio::pin!(waiting);
            assert!(poll_once(waiting.as_mut()).await.is_none(), "it waits");
            assert_eq!(folder.names(), ["abc.part"]);
        }
        assert!(folder.names().is_empty());
        // Let go, it saves.
        provider.let_a_save_go();
        let saved = provider.save(&first, &target, &options).await.unwrap();
        assert!(saved.audio.is_file());
        assert_eq!(folder.names(), ["abc.cover.png", "abc.wav"]);
    }

    /// Polls a future once and gives what it answered, if it did.
    async fn poll_once<F: std::future::Future>(future: std::pin::Pin<&mut F>) -> Option<F::Output> {
        let mut future = Some(future);
        std::future::poll_fn(move |context| {
            let polled = future.take().expect("polled once").poll(context);
            std::task::Poll::Ready(match polled {
                std::task::Poll::Ready(output) => Some(output),
                std::task::Poll::Pending => None,
            })
        })
        .await
    }

    #[tokio::test]
    async fn the_fake_provider_has_a_notice_about_saving_only_when_given_one() {
        assert_eq!(FakeProvider::new().save_notice(), None);
        let provider = FakeProvider::new().with_save_notice("Saving asks as your account.");
        assert_eq!(
            provider.save_notice().as_deref(),
            Some("Saving asks as your account.")
        );
        // Having something to say changes nothing else about it.
        let known = provider.tracks()[0].id.clone();
        check_conformance(&provider, &known).await;
    }

    #[tokio::test]
    async fn the_listeners_playlist_can_be_edited_only_signed_in() {
        let provider = FakeProvider::new();
        let mix: PlaylistId = "fake:pl2".parse().unwrap();
        let (playlist, tracks) = provider.playlist(&mix).await.unwrap();
        assert!(!playlist.editable);
        assert_eq!(tracks.len(), 2);

        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let added: TrackId = "fake:t1".parse().unwrap();
        provider
            .playlist_add(&mix, std::slice::from_ref(&added))
            .await
            .unwrap();
        let (playlist, tracks) = provider.playlist(&mix).await.unwrap();
        assert!(playlist.editable);
        assert_eq!(playlist.track_count, Some(3));
        assert_eq!(tracks.last().map(|track| &track.id), Some(&added));

        // The service's own playlist is not the listener's to change.
        let theirs: PlaylistId = "fake:pl1".parse().unwrap();
        assert!(provider.playlist_add(&theirs, &[added]).await.is_err());
    }

    #[tokio::test]
    async fn the_listener_makes_renames_and_deletes_playlists() {
        let provider = FakeProvider::new();
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let track: TrackId = "fake:t1".parse().unwrap();
        let made = provider
            .playlist_create(&NewPlaylist {
                title: " Evening ".into(),
                description: " Slow ones. ".into(),
                privacy: PlaylistPrivacy::Unlisted,
                tracks: vec![track.clone()],
            })
            .await
            .unwrap();
        assert_eq!(made.id.to_string(), "fake:pl3");
        assert_eq!(made.title, "Evening");
        assert_eq!(made.track_count, Some(1));
        assert_eq!(
            provider.playlist_details(&made.id),
            Some(("Slow ones.".to_owned(), PlaylistPrivacy::Unlisted))
        );
        // The newest comes first, ahead of the one that was there.
        let titles = |items: Vec<Item>| -> Vec<String> {
            items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Playlist(playlist) => Some(playlist.title),
                    _ => None,
                })
                .collect()
        };
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert_eq!(
            titles(library),
            ["Evening", "My Mix", "Static and Lanterns"]
        );

        // Only what is given changes.
        provider
            .playlist_edit(&made.id, Some("Late evening"), None)
            .await
            .unwrap();
        assert_eq!(
            provider.playlist(&made.id).await.unwrap().0.title,
            "Late evening"
        );
        provider
            .playlist_edit(&made.id, None, Some("Slower ones."))
            .await
            .unwrap();
        assert_eq!(
            provider.playlist_details(&made.id),
            Some(("Slower ones.".to_owned(), PlaylistPrivacy::Unlisted))
        );
        assert_eq!(
            provider.playlist(&made.id).await.unwrap().0.title,
            "Late evening"
        );

        // The service's own playlist is not the listener's to rename or
        // delete, and a deleted one is gone for good.
        let theirs: PlaylistId = "fake:pl1".parse().unwrap();
        assert!(
            provider
                .playlist_edit(&theirs, Some("Mine now"), None)
                .await
                .is_err()
        );
        assert!(provider.playlist_delete(&theirs).await.is_err());
        provider.playlist_delete(&made.id).await.unwrap();
        assert!(provider.playlist(&made.id).await.is_err());
        assert!(provider.playlist_delete(&made.id).await.is_err());
        // The next one made does not take the id of the one that went.
        let next = provider
            .playlist_create(&NewPlaylist {
                title: "Morning".into(),
                ..NewPlaylist::default()
            })
            .await
            .unwrap();
        assert_eq!(next.id.to_string(), "fake:pl4");
    }

    #[tokio::test]
    async fn what_was_played_is_kept_and_leads_the_history() {
        let provider = FakeProvider::new();
        let (first, second): (TrackId, TrackId) =
            ("fake:t1".parse().unwrap(), "fake:t4".parse().unwrap());
        // Nobody to keep it for.
        assert!(matches!(
            provider.report_played(&first).await,
            Err(ProviderError::AuthRequired)
        ));
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        provider.report_played(&first).await.unwrap();
        provider.report_played(&second).await.unwrap();
        provider.report_played(&first).await.unwrap();
        assert_eq!(
            provider.played(),
            [first.clone(), second.clone(), first.clone()]
        );
        let history = provider.library(LibrarySection::History).await.unwrap();
        let ids: Vec<&str> = history
            .iter()
            .filter_map(|item| match item {
                Item::Track(track) => Some(track.id.raw()),
                _ => None,
            })
            .collect();
        // The latest first, each track once.
        assert_eq!(ids, ["t1", "t4", "t3", "t5"]);
        let unknown: TrackId = "fake:nothing".parse().unwrap();
        assert!(provider.report_played(&unknown).await.is_err());
    }

    #[tokio::test]
    async fn a_dislike_takes_the_place_of_a_like() {
        let provider = FakeProvider::new();
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let track: TrackId = "fake:t1".parse().unwrap();
        provider.rate(&track, LikeStatus::Liked).await.unwrap();
        provider.rate(&track, LikeStatus::Disliked).await.unwrap();
        assert_eq!(
            provider.track(&track).await.unwrap().like,
            LikeStatus::Disliked
        );
        let liked = provider.library(LibrarySection::Liked).await.unwrap();
        assert!(liked.is_empty());
    }

    #[tokio::test]
    async fn a_rating_shows_wherever_the_track_does() {
        let provider = FakeProvider::new();
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let track: TrackId = "fake:t1".parse().unwrap();
        provider.rate(&track, LikeStatus::Liked).await.unwrap();
        assert_eq!(
            provider.track(&track).await.unwrap().like,
            LikeStatus::Liked
        );
        let home = provider.home().await.unwrap();
        let Item::Track(first) = &home.shelves[0].items[0] else {
            panic!("a track");
        };
        assert_eq!(first.like, LikeStatus::Liked);
    }

    #[tokio::test]
    async fn some_tracks_have_lyrics_and_some_have_none() {
        let provider = FakeProvider::new();
        let lyrics_of = async |n: usize| provider.lyrics(&provider.tracks()[n].id).await.unwrap();
        let plain = lyrics_of(0).await.expect("the first track has lyrics");
        assert!(matches!(&plain.body, LyricsBody::Plain(text) if text.lines().count() == 5));
        assert_eq!(plain.source, "Source: Fake Music");
        let timed = lyrics_of(1).await.expect("the second track has lyrics");
        let LyricsBody::Synced(lines) = &timed.body else {
            panic!("the second track's lyrics are timed");
        };
        assert_eq!(lines[1].start, Duration::from_secs(6));
        assert_eq!(timed.line_at(Duration::from_secs(7)), Some(1));
        assert_eq!(lyrics_of(2).await, None);

        let unknown = TrackId::new(provider.id().clone(), "nope").unwrap();
        assert!(matches!(
            provider.lyrics(&unknown).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn comments_come_a_part_at_a_time_and_some_tracks_have_none() {
        let provider = FakeProvider::new();
        let busy = provider.tracks()[0].id.clone();
        let first = provider.comments(&busy, None).await.unwrap();
        assert_eq!(first.total.as_deref(), Some("47"));
        assert_eq!(first.comments.len(), FakeProvider::COMMENTS_AT_A_TIME);
        let second = provider
            .comments(&busy, first.more.as_deref())
            .await
            .unwrap();
        assert_eq!(second.total, None, "only the first part counts them");
        let third = provider
            .comments(&busy, second.more.as_deref())
            .await
            .unwrap();
        assert_eq!(third.comments.len(), 7);
        assert_eq!(third.more, None);
        assert!(provider.comments(&busy, Some("nonsense")).await.is_err());

        let few = provider.tracks()[1].id.clone();
        let all = provider.comments(&few, None).await.unwrap();
        assert_eq!((all.comments.len(), all.more), (3, None));

        let none = provider.tracks()[2].id.clone();
        assert_eq!(
            provider.comments(&none, None).await.unwrap(),
            Comments::default()
        );
    }

    #[tokio::test]
    async fn the_podcast_is_found_opened_and_played() {
        let provider = FakeProvider::new();
        let shows = SearchQuery {
            text: "signal".into(),
            filter: Some(SearchFilter::Podcasts),
        };
        let found = provider.search(&shows).await.unwrap();
        let [Item::Podcast(show)] = found.shelves[0].items.as_slice() else {
            panic!("one podcast: {found:?}");
        };
        let (opened, episodes) = provider.podcast(&show.id).await.unwrap();
        assert_eq!(opened.title, "Signal and Noise");
        assert!(opened.description.is_some());
        assert_eq!(episodes.len(), 6);
        // An episode is a track to everything that plays.
        let episode = &episodes[3];
        assert_eq!(episode.track.duration, Some(Duration::from_secs(121 * 60)));
        assert_eq!(
            provider.track(&episode.track.id).await.unwrap(),
            episode.track
        );
        provider
            .playback(&episode.track.id, &ResolveOptions::default())
            .await
            .unwrap();

        let named = SearchQuery {
            text: "chord".into(),
            filter: Some(SearchFilter::Episodes),
        };
        let found = provider.search(&named).await.unwrap();
        assert_eq!(found.tracks().count(), 1);
        assert!(matches!(found.shelves[0].items[0], Item::Episode(_)));
    }

    #[tokio::test]
    async fn uploads_and_saved_podcasts_are_the_listeners_own() {
        let provider = FakeProvider::new();
        assert!(matches!(
            provider.library(LibrarySection::Uploads).await,
            Err(ProviderError::AuthRequired)
        ));
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let uploads = provider.library(LibrarySection::Uploads).await.unwrap();
        assert_eq!(uploads.len(), 2);
        // An upload plays, and no search finds it.
        let Item::Track(upload) = &uploads[0] else {
            panic!("a track");
        };
        provider
            .playback(&upload.id, &ResolveOptions::default())
            .await
            .unwrap();
        let search = provider.search(&SearchQuery::new("kitchen")).await.unwrap();
        assert_eq!(search.tracks().count(), 0);
        // The podcast is listed once it is followed, and only then.
        let saved = provider.library(LibrarySection::Podcasts).await.unwrap();
        assert_eq!(saved, []);
        let show = provider.podcast.id.clone();
        provider.set_subscribed(&show, true).await.unwrap();
        let saved = provider.library(LibrarySection::Podcasts).await.unwrap();
        assert!(matches!(saved.as_slice(), [Item::Podcast(podcast)] if podcast.subscribed));
        assert!(provider.podcast(&show).await.unwrap().0.subscribed);
    }

    #[tokio::test]
    async fn an_episode_goes_on_from_where_it_was_left_and_a_song_does_not() {
        let provider = FakeProvider::new();
        let episode = provider.episodes[0].track.id.clone();
        let song = provider.tracks()[0].id.clone();
        let at = Duration::from_secs;
        assert_eq!(provider.resume_at(&episode).await, Ok(None));
        for track in [&episode, &song] {
            provider
                .note_position(track, Listened::LeftAt(at(300)))
                .await
                .unwrap();
        }
        assert_eq!(provider.resume_at(&episode).await, Ok(Some(at(300))));
        assert_eq!(provider.resume_at(&song).await, Ok(None));
        provider
            .note_position(&episode, Listened::ToTheEnd)
            .await
            .unwrap();
        assert_eq!(provider.resume_at(&episode).await, Ok(None));
        assert!(provider.heard_out(&episode) && !provider.heard_out(&song));
        assert_eq!(provider.noted().len(), 3);
        assert_eq!(provider.resumes_asked().len(), 4);

        // One that does not say it keeps places still would: what it
        // says is what the core goes by.
        let silent = FakeProvider::new().without(Capability::Positions);
        assert!(!silent.capabilities().has(Capability::Positions));
        assert!(silent.capabilities().has(Capability::Subscriptions));
    }

    #[tokio::test]
    async fn a_list_of_shows_follows_the_podcast() {
        let provider = FakeProvider::new();
        let list = b"<opml><body><outline xmlUrl='https://a.example/feed'/></body></opml>";
        assert_eq!(
            provider.import_subscriptions(list).await,
            Err(ProviderError::AuthRequired)
        );
        provider.sign_in(FakeProvider::credentials()).await.unwrap();
        let imported = provider.import_subscriptions(list).await.unwrap();
        assert_eq!((imported.added, imported.already), (1, 0));
        let imported = provider.import_subscriptions(list).await.unwrap();
        assert_eq!((imported.added, imported.already), (0, 1));
        assert!(provider.show().subscribed);
        assert!(provider.import_subscriptions(b"words").await.is_err());
    }

    #[tokio::test]
    async fn search_matches_title_and_artist() {
        let provider = FakeProvider::new();
        let by_title = provider
            .search(&SearchQuery::new("lantern"))
            .await
            .expect("search");
        assert_eq!(by_title.tracks().count(), 2);
        let by_artist = provider
            .search(&SearchQuery::new("placeholders"))
            .await
            .expect("search");
        assert_eq!(by_artist.tracks().count(), 2);
    }

    #[tokio::test]
    async fn suggestions_are_names_from_the_catalogue_that_hold_what_was_typed() {
        let provider = FakeProvider::new();
        let shown = |suggestions: &[SearchSuggestion]| -> Vec<String> {
            suggestions
                .iter()
                .map(|suggestion| {
                    // What was typed, in brackets.
                    suggestion
                        .parts
                        .iter()
                        .map(|part| match part.typed {
                            true => format!("[{}]", part.text),
                            false => part.text.clone(),
                        })
                        .collect()
                })
                .collect()
        };
        // Names that start with it come first.
        let found = provider.search_suggestions("lan").await.unwrap();
        assert_eq!(
            shown(&found),
            [
                "[Lan]tern Song",
                "[Lan]terns",
                "Paper [Lan]terns",
                "Static and [Lan]terns"
            ]
        );
        // Each is a search that finds something.
        for suggestion in &found {
            let results = provider
                .search(&SearchQuery::new(suggestion.query.as_str()))
                .await
                .unwrap();
            assert!(!results.shelves[0].items.is_empty(), "{}", suggestion.query);
        }
        // A space typed after a word is part of what is looked for.
        let found = provider.search_suggestions(" Paper ").await.unwrap();
        assert_eq!(shown(&found), ["[Paper ]Lanterns"]);

        assert_eq!(provider.search_suggestions("zzz").await.unwrap(), []);
        assert_eq!(provider.search_suggestions("   ").await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_long_library_comes_in_parts_to_its_end() {
        let provider = FakeProvider::new().with_generated(250);
        let songs = LibrarySection::Tracks;
        let refused = provider.library_part(songs, Some("100")).await;
        assert_eq!(refused, Err(ProviderError::AuthRequired));
        let known = provider.tracks()[0].id.clone();
        check_account(&provider, FakeProvider::credentials(), &known).await;
        provider
            .sign_in(FakeProvider::credentials())
            .await
            .expect("signs in");

        let mut listed = Vec::new();
        let mut parts = Vec::new();
        let mut more = None;
        loop {
            let part = provider.library_part(songs, more.as_deref()).await.unwrap();
            parts.push(part.items.len());
            listed.extend(part.items);
            more = part.more;
            if more.is_none() {
                break;
            }
        }
        assert_eq!(parts, [100, 100, 53]);
        let ids: HashSet<_> = listed
            .iter()
            .filter_map(Item::track)
            .map(|t| &t.id)
            .collect();
        assert_eq!(ids.len(), 253, "each song once");
    }

    #[tokio::test]
    async fn a_long_catalogue_still_suggests_only_a_few() {
        let provider = FakeProvider::new().with_generated(500);
        let found = provider.search_suggestions("track").await.unwrap();
        assert_eq!(found.len(), FakeProvider::SUGGESTIONS);
        assert_eq!(found[0].query, "Generated Track 1");
        // A name from the catalogue proper that starts with it leads.
        let found = provider.search_suggestions("t").await.unwrap();
        assert_eq!(found.len(), FakeProvider::SUGGESTIONS);
        assert_eq!(found[0].query, "Test Signals");
    }

    #[tokio::test]
    async fn the_catalogue_hangs_together() {
        let provider = FakeProvider::new();
        let everything = provider
            .search(&SearchQuery::new("lantern"))
            .await
            .expect("search");
        assert_eq!(everything.top, None, "no artist is called that");
        // Two songs, the album and the playlist.
        assert_eq!(everything.shelves[0].items.len(), 4);

        let Some(Item::Album(album)) = everything.shelves[0].items.get(2) else {
            panic!("an album follows the songs");
        };
        let (opened, tracks) = provider.album(&album.id).await.expect("album");
        assert_eq!(opened.title, "Lanterns");
        assert_eq!(tracks.len(), 2);

        let artist = tracks[0].artists[0].id.clone().expect("artists have pages");
        let (artist, page) = provider.artist(&artist).await.expect("artist");
        assert_eq!(artist.name, "Nadia Rowe");
        assert_eq!(page.shelves.len(), 2);

        let by_name = provider
            .search(&SearchQuery::new("nadia"))
            .await
            .expect("search");
        assert!(matches!(by_name.top, Some(Item::Artist(_))));
    }

    /// A resolver that needs one made-up program, which is missing.
    struct Needy;

    fn missing_program() -> Requirement {
        Requirement {
            name: "some-program".into(),
            purpose: "finds the audio".into(),
            state: RequirementState::Missing,
            version: None,
            location: None,
            note: None,
            advice: "Install some-program.".into(),
        }
    }

    #[async_trait]
    impl StreamResolver for Needy {
        fn name(&self) -> &str {
            "needy"
        }

        async fn requirements(&self) -> Vec<Requirement> {
            vec![missing_program()]
        }

        async fn resolve(&self, track: &TrackId, _: &ResolveOptions) -> Result<StreamDescriptor> {
            Err(ProviderError::NotFound(track.to_string()))
        }
    }

    #[tokio::test]
    async fn the_fake_provider_needs_nothing_unless_given_a_resolver_to_speak_for() {
        let provider = FakeProvider::new();
        assert_eq!(provider.requirements().await, Vec::new());

        let provider = provider.with_requirements_of(Arc::new(Needy));
        assert_eq!(provider.requirements().await, vec![missing_program()]);
        // It still plays without the program, and still conforms.
        let known = provider.tracks()[0].id.clone();
        check_conformance(&provider, &known).await;
    }

    #[test]
    #[should_panic(expected = "does not say how to get it")]
    fn a_requirement_that_is_not_met_must_say_how_to_get_it() {
        check_requirements(&[Requirement {
            advice: String::new(),
            ..missing_program()
        }]);
    }

    #[test]
    #[should_panic(expected = "two requirements are called")]
    fn requirements_must_not_share_a_name() {
        check_requirements(&[missing_program(), missing_program()]);
    }
}
