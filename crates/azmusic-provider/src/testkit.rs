// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A fake provider and the conformance suite.
//!
//! [`FakeProvider`] serves a small in-memory catalogue so the core and the UI
//! can be developed and tested with no network. [`check_conformance`] is the
//! set of rules every provider must follow; each provider crate runs it
//! against itself in its tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, Page,
    Playlist, PlaylistId, ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Track,
    TrackId,
};

use crate::{
    Account, AuthState, Capabilities, Capability, Credentials, LibrarySection, LinkTarget,
    NewPlaylist, Playback, PlaylistPrivacy, Provider, ProviderError, Requirement, RequirementState,
    ResolveOptions, Result, StreamDescriptor, StreamResolver,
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
/// one of the listener's own, who can make more. Signing in takes
/// [`FakeProvider::SIGN_IN`]. It keeps what it was told was played
/// ([`FakeProvider::played`]).
#[derive(Debug, Clone)]
pub struct FakeProvider {
    id: ProviderId,
    tracks: Vec<Track>,
    albums: Vec<Album>,
    artists: Vec<Artist>,
    playlist: Playlist,
    /// Shared by every copy of the provider, as an account is. The
    /// listener's own playlists are here too ([`Listener::lists`]).
    listener: Arc<Mutex<Listener>>,
    /// When set, every track plays this instead of a `fake://` address.
    stream_url: Option<String>,
    /// When set, the provider reports this resolver's requirements as its
    /// own. It never plays through it.
    needs: Option<Needs>,
}

/// A resolver asked only what it needs.
#[derive(Clone)]
struct Needs(Arc<dyn StreamResolver>);

impl std::fmt::Debug for Needs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Needs").field(&self.0.name()).finish()
    }
}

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
        Self {
            id,
            tracks,
            albums,
            artists,
            playlist,
            listener: Arc::new(Mutex::new(listener)),
            stream_url: None,
            needs: None,
        }
    }

    /// What to sign in with: `Credentials::CookieHeader` holding this word.
    pub const SIGN_IN: &'static str = "demo";

    /// The name of the account that signs in.
    pub const LISTENER: &'static str = "Demo Listener";

    /// The credentials the fake service accepts.
    pub fn credentials() -> Credentials {
        Credentials::CookieHeader(Self::SIGN_IN.to_owned())
    }

    fn listener(&self) -> MutexGuard<'_, Listener> {
        self.listener
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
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

    /// Makes every track play `url`, so a real audio engine has something
    /// to play. Without this, tracks resolve to `fake://` addresses that
    /// only a test engine accepts.
    #[must_use]
    pub fn with_stream_url(mut self, url: impl Into<String>) -> Self {
        self.stream_url = Some(url.into());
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

    /// Adds `count` generated tracks to the catalogue, all matching the
    /// search "track". For trying the interface with a long list.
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
        Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Explore)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::History)
            .with(Capability::Rating)
            .with(Capability::PlaylistEditing)
            .with(Capability::Radio)
            .with(Capability::PlayReporting)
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
            Credentials::CookieHeader(word) if word.trim() == Self::SIGN_IN => {
                self.listener().signed_in = true;
                Ok(Account {
                    name: Self::LISTENER.to_owned(),
                    avatar_url: None,
                    premium: Some(false),
                })
            }
            _ => Err(ProviderError::Other(format!(
                "Fake Music is signed in to with the word {}",
                Self::SIGN_IN
            ))),
        }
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

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        drop(self.account()?);
        let tracks = |tracks: Vec<Track>| self.rated(tracks).into_iter().map(Item::Track).collect();
        Ok(match section {
            LibrarySection::Playlists => self
                .own_playlists()
                .chain([Item::Playlist(self.playlist.clone())])
                .collect(),
            LibrarySection::Tracks => tracks(self.tracks.iter().take(3).cloned().collect()),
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
    /// `album`, `artist` and `playlist`.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let (kind, raw) = url.strip_prefix("https://fake.example/")?.split_once('/')?;
        let id = self.id.clone();
        match kind {
            "track" => TrackId::new(id, raw).ok().map(LinkTarget::Track),
            "album" => AlbumId::new(id, raw).ok().map(LinkTarget::Album),
            "artist" => ArtistId::new(id, raw).ok().map(LinkTarget::Artist),
            "playlist" => PlaylistId::new(id, raw).ok().map(LinkTarget::Playlist),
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

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        self.track(track).await?;
        let url = match &self.stream_url {
            Some(url) => url.clone(),
            None => format!("fake://{}", track.raw()),
        };
        Ok(Playback::Stream(StreamDescriptor::from_url(url)))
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
                        .collect(),
                )],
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
            .tracks
            .iter()
            .find(|t| &t.id == id)
            .cloned()
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        Ok(self.rated([track]).remove(0))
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
///
/// Nobody must be signed in when this is called. [`check_account`] has the
/// rules for a provider that can be signed in to.
pub async fn check_conformance(provider: &dyn Provider, known_track: &TrackId) {
    let id = provider.id().clone();
    let caps = provider.capabilities();
    assert_eq!(
        known_track.provider(),
        &id,
        "known_track must belong to the provider under test"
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
            // A provider with a library but no history still refuses the
            // history, in its own way.
            if capability != Capability::History || !caps.has(Capability::Library) {
                assert_unsupported(result, capability);
            }
        } else if caps.has(Capability::Auth) {
            assert!(
                matches!(result, Err(ProviderError::AuthRequired)),
                "{capability:?} with nobody signed in must be AuthRequired, got {result:?}"
            );
        }
    }
    if !caps.has(Capability::Lyrics) {
        assert_unsupported(provider.lyrics(known_track).await, Capability::Lyrics);
    }
    if !caps.has(Capability::Auth) {
        assert_unsupported(provider.sign_out().await, Capability::Auth);
    }

    check_requirements(&provider.requirements().await);

    provider
        .playback(known_track, &ResolveOptions::default())
        .await
        .expect("a known track must be playable");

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

/// Fails unless every item is the provider's own.
fn assert_own(id: &ProviderId, items: &[Item], what: &str) {
    for item in items {
        let provider = match item {
            Item::Track(track) => track.id.provider(),
            Item::Album(album) => album.id.provider(),
            Item::Artist(artist) => artist.id.provider(),
            Item::Playlist(playlist) => playlist.id.provider(),
        };
        assert_eq!(provider, id, "{what} holds a foreign id");
    }
}

/// The rules for a provider that can be signed in to, checked by signing
/// in with `credentials`, which must be good. Nobody must be signed in
/// when this is called, and nobody is afterwards.
///
/// 1. Signing in says whose account it is, and [`Provider::auth_state`]
///    agrees until signing out.
/// 2. Every advertised part of the library opens and holds only the
///    provider's own ids.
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

    let mut sections = Vec::new();
    if caps.has(Capability::Library) {
        sections.extend([
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Liked,
        ]);
    }
    if caps.has(Capability::History) {
        sections.push(LibrarySection::History);
    }
    for section in sections {
        let items = provider
            .library(section)
            .await
            .unwrap_or_else(|error| panic!("{section:?} of the library opens: {error}"));
        assert_own(&id, &items, "the library");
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
    let own_items = |items: &[Item], what: &str| {
        for item in items {
            let provider = match item {
                Item::Track(track) => track.id.provider(),
                Item::Album(album) => album.id.provider(),
                Item::Artist(artist) => artist.id.provider(),
                Item::Playlist(playlist) => playlist.id.provider(),
            };
            assert_eq!(provider, &id, "{what} holds a foreign id");
        }
    };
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
    async fn fake_provider_conforms() {
        let provider = FakeProvider::new();
        let known = provider.tracks()[0].id.clone();
        check_conformance(&provider, &known).await;
        check_account(&provider, FakeProvider::credentials(), &known).await;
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
