// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The YouTube Music provider.
//!
//! This talks to a service that has no public API for what a music player
//! needs, so everything here depends on behaviour YouTube can change without
//! notice. The crate is laid out to contain that:
//!
//! - Catalogue, search and library calls go through the `ytmapi-rs` crate,
//!   in the `catalog` module, and their replies are read there, in `browse`
//!   and in `listing`. Everything works signed out except the library,
//!   rating, playlist editing and saying what was played (`playlists`,
//!   `played`). Podcasts are read in `podcasts` and what listeners wrote
//!   under a song in `comments`.
//! - Signing in is by the cookies of a browser that is signed in
//!   (`cookies`). They are kept in the [`SecretStore`] the provider is
//!   given, and while they are accepted every request is made as that
//!   account. The user brings them as a file or pasted, or has them read
//!   out of the browser, which yt-dlp does (`browser`).
//! - Finding the audio stream is behind [`StreamResolver`], because it is the
//!   part that breaks most often. The resolver shipped today runs the
//!   external `yt-dlp` program ([`YtDlpResolver`]), which its own maintainers
//!   fix within days of a YouTube change and which users can update without
//!   waiting for an azmusic release. Saving a song as a file is the
//!   resolver's as well (`saving`); its cover is fetched in `cover`.
//!
//! azmusic is not affiliated with or endorsed by YouTube or Google.

mod browse;
mod browser;
mod catalog;
mod comments;
mod cookies;
mod cover;
mod listing;
mod lyrics;
mod moods;
mod played;
mod playlists;
mod podcasts;
mod ratings;
mod request;
mod requirements;
mod saving;
mod suggestions;
mod ytdlp;

use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, CategoryId, Comments, Episode, Item, LikeStatus, Page,
    Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchFilter, SearchQuery, SearchResults,
    SearchSuggestion, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Browser, Capabilities, Capability, Credentials, LibraryPart,
    LibrarySection, LinkTarget, MemorySecrets, NewPlaylist, Playback, Provider, ProviderError,
    Requirement, ResolveOptions, Result, SaveTarget, SavedFile, SecretStore, SignInMethod,
    StreamResolver,
};

use catalog::Landing;

pub use ytdlp::YtDlpResolver;

/// The provider id that prefixes every YouTube Music item id.
pub const PROVIDER_ID: &str = "ytmusic";

/// The web address of a track, for sharing and for the stream resolver.
pub fn watch_url(track: &TrackId) -> String {
    format!("https://music.youtube.com/watch?v={}", track.raw())
}

/// Whether `raw` looks like a YouTube video id. Checked before an id is put
/// on a command line or into a URL.
pub fn is_video_id(raw: &str) -> bool {
    (6..=20).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The host of the service's web addresses.
const WEB_HOST: &str = "music.youtube.com";

/// Whether `raw` could be the id of an album, artist or playlist: the same
/// characters as a video id, and no longer than the service makes them.
fn is_page_id(raw: &str) -> bool {
    (2..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `raw` could be the id of a podcast's page.
fn is_show_id(raw: &str) -> bool {
    raw.len() > podcasts::SHOW_PREFIX.len()
        && raw.starts_with(podcasts::SHOW_PREFIX)
        && is_page_id(raw)
}

/// What a `https://music.youtube.com/...` address points at.
///
/// A track's address can also name the playlist it was playing from
/// (`watch?v=...&list=...`); the track is what the link is to.
fn link_target(provider: &ProviderId, url: &str) -> Option<LinkTarget> {
    let url = url::Url::parse(url).ok()?;
    if url.scheme() != "https" || url.host_str() != Some(WEB_HOST) {
        return None;
    }
    let parameter = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let mut path = url.path_segments()?;
    match (path.next()?, path.next()) {
        ("watch", None) => {
            let raw = parameter("v").filter(|raw| is_video_id(raw))?;
            TrackId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Track)
        }
        ("playlist", None) => {
            let raw = parameter("list").filter(|raw| is_page_id(raw))?;
            PlaylistId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Playlist)
        }
        ("channel", Some(raw)) if is_page_id(raw) => ArtistId::new(provider.clone(), raw)
            .ok()
            .map(LinkTarget::Artist),
        // Albums are browse pages whose ids start this way.
        ("browse", Some(raw)) if raw.starts_with("MPREb_") && is_page_id(raw) => {
            AlbumId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Album)
        }
        // So are podcasts. The address the service gives out for sharing
        // one is a playlist's, though, and opens as a playlist.
        ("browse", Some(raw)) if is_show_id(raw) => PodcastId::new(provider.clone(), raw)
            .ok()
            .map(LinkTarget::Podcast),
        // An episode's page is named after the video it plays.
        ("browse", Some(raw)) if raw.starts_with("MPED") => {
            let raw = raw.strip_prefix("MPED").filter(|raw| is_video_id(raw))?;
            TrackId::new(provider.clone(), raw)
                .ok()
                .map(LinkTarget::Track)
        }
        _ => None,
    }
}

/// The YouTube Music provider.
///
/// Signed out it can search, open the home and explore pages, the moods
/// and genres and album, artist, playlist and podcast pages, look one
/// track up, read what listeners wrote under it, find the radio that
/// follows a track and make a track playable. Signed in with a browser's
/// cookies it also reads the library, the liked songs, the listening
/// history, the saved podcasts and the listener's uploaded songs, rates
/// tracks, adds to and removes from playlists, makes, renames and deletes
/// playlists, and tells the service what was played.
pub struct YtMusicProvider {
    id: ProviderId,
    resolver: Arc<dyn StreamResolver>,
    catalog: Arc<dyn catalog::CatalogSource>,
    secrets: Arc<dyn SecretStore>,
    /// What became of the sign-in kept from an earlier run. Held while it
    /// is tried, so two callers do not both try, and through a sign-in and
    /// a sign-out: whichever of these began last is the one that counts.
    kept: tokio::sync::Mutex<Kept>,
    /// The ratings made in this session, which outweigh the service's
    /// lists while those catch up.
    recent: std::sync::Mutex<ratings::RecentRatings>,
    /// The playlists made, renamed and deleted in this session, likewise.
    recent_playlists: std::sync::Mutex<playlists::RecentPlaylists>,
    /// The queue the last song asked for by itself came with, until its
    /// radio is asked for.
    came_with: std::sync::Mutex<Option<CameWith>>,
    /// Where the cookies are written for a stream asked for as the
    /// account. Without one, streams are always asked for as nobody.
    cookie_dir: Option<std::path::PathBuf>,
    /// The yt-dlp that reads a browser's cookies for signing in, and how
    /// long it gets. The one on `PATH`, as for streams.
    browser_reader: std::path::PathBuf,
    browser_wait: std::time::Duration,
}

/// The queue after a song, as it came with the song itself.
struct CameWith {
    song: TrackId,
    queue: Vec<Track>,
    when: std::time::Instant,
}

/// How long such a queue is good for. Opening a link asks for the song and
/// then at once for its radio.
const COMES_WITH: std::time::Duration = std::time::Duration::from_secs(30);

/// What became of the sign-in kept from an earlier run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// Not looked for yet, or looked for when the service could not be
    /// reached.
    Untried,
    /// Used, absent, or replaced by signing in or out since.
    Settled,
    /// The service no longer takes it.
    Refused,
}

impl std::fmt::Debug for YtMusicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtMusicProvider")
            .field("resolver", &self.resolver.name())
            .finish()
    }
}

impl YtMusicProvider {
    /// The queue the service plays from `track`, the track itself first.
    async fn watch_queue(&self, track: &TrackId) -> Result<Vec<Track>> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        self.catalog.watch_queue(&self.id, track.raw()).await
    }

    /// Fails unless an account is signed in, so a request that needs one
    /// is not sent without.
    fn signed_in(&self) -> Result<()> {
        if self.catalog.account().is_some() {
            Ok(())
        } else if self.catalog.expired() {
            Err(ProviderError::AuthExpired)
        } else {
            Err(ProviderError::AuthRequired)
        }
    }

    /// Whether an id is one of this provider's and safe to put in a
    /// request for a page.
    fn is_mine(&self, provider: &ProviderId, raw: &str) -> bool {
        provider == &self.id && is_page_id(raw)
    }

    /// A provider that finds streams with `resolver`. A sign-in lasts
    /// until the program ends unless [`Self::with_secrets`] gives it
    /// somewhere to be kept.
    pub fn new(resolver: Arc<dyn StreamResolver>) -> Self {
        Self::with_catalog(resolver, Arc::new(catalog::Catalog::default()))
    }

    /// Keeps the sign-in in `secrets`, and looks there for one from an
    /// earlier run the first time [`Provider::auth_state`] is asked.
    #[must_use]
    pub fn with_secrets(mut self, secrets: Arc<dyn SecretStore>) -> Self {
        self.secrets = secrets;
        self
    }

    /// Lets streams be asked for as the signed-in account, when the core
    /// says to: the sign-in is then written to a file in `dir` for the
    /// length of each call to the resolver, readable by the user alone.
    /// Give a directory that is the user's own and not kept across
    /// logins, such as one under `$XDG_RUNTIME_DIR`.
    ///
    /// It is also where a browser's cookies are put for the moment it
    /// takes to pick the service's out of them, so without one no browser
    /// is offered to sign in from ([`Provider::sign_in_browsers`]).
    #[must_use]
    pub fn with_cookie_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.cookie_dir = Some(dir.into());
        self
    }

    /// The sign-in as a file for the resolver, if someone is signed in and
    /// there is somewhere to put it. `None` means ask as nobody; why is
    /// logged, since the user chose otherwise.
    async fn cookie_file(&self) -> Option<cookies::CookieFile> {
        self.catalog.account()?;
        let Some(dir) = &self.cookie_dir else {
            tracing::warn!("there is nowhere private to put the sign-in for the stream resolver");
            return None;
        };
        let header = match self.secrets.load(PROVIDER_ID).await {
            Ok(Some(header)) => header,
            Ok(None) => {
                tracing::warn!("the sign-in is not kept, so the stream is asked for without it");
                return None;
            }
            Err(error) => {
                tracing::warn!(%error, "could not read the kept sign-in for the stream resolver");
                return None;
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        match cookies::CookieFile::write(dir, &header, now) {
            Ok(file) => Some(file),
            Err(error) => {
                tracing::warn!(%error, "could not write the sign-in for the stream resolver");
                None
            }
        }
    }

    /// `options` as the resolver is to have them: with the sign-in as a
    /// file, when it is to ask as the account. The file lasts as long as
    /// what is returned beside them.
    async fn for_resolver(
        &self,
        options: &ResolveOptions,
    ) -> (Option<cookies::CookieFile>, ResolveOptions) {
        let cookies = if options.as_account {
            self.cookie_file().await
        } else {
            None
        };
        let options = ResolveOptions {
            cookies_file: cookies.as_ref().map(|file| file.path().to_owned()),
            ..options.clone()
        };
        (cookies, options)
    }

    /// Reads the service's cookies out of the browser with this id, and
    /// gives the browser with them. The error is in words for the user.
    async fn browser_cookies(&self, id: &str) -> Result<(browser::Known, String)> {
        // Only a browser of the fixed list is ever named to yt-dlp.
        let Some(known) = browser::Known::from_id(id) else {
            return Err(ProviderError::Other(
                "that is not a browser azmusic can read a sign-in from".into(),
            ));
        };
        let failed = |failure: browser::Failure| ProviderError::Other(failure.words(known));
        let Some(dir) = &self.cookie_dir else {
            return Err(failed(browser::Failure::NoPlace));
        };
        browser::read(&self.browser_reader, dir, known, self.browser_wait)
            .await
            .map(|header| (known, header))
            .map_err(failed)
    }

    fn recent(&self) -> std::sync::MutexGuard<'_, ratings::RecentRatings> {
        self.recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn came_with(&self) -> std::sync::MutexGuard<'_, Option<CameWith>> {
        self.came_with
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn recent_playlists(&self) -> std::sync::MutexGuard<'_, playlists::RecentPlaylists> {
        self.recent_playlists
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The id of a playlist that could be the user's own to rename or
    /// delete: well formed, and not a list the service keeps itself.
    fn own_playlist_id<'a>(&self, playlist: &'a PlaylistId) -> Result<&'a str> {
        let raw = self.playlist_id(playlist)?;
        if playlists::kept_by_the_service(raw) {
            return Err(ProviderError::Other(
                "This list is kept by YouTube Music and cannot be renamed or deleted.".into(),
            ));
        }
        Ok(raw)
    }

    /// The ids of tracks, checked to be this provider's and well formed.
    fn video_ids<'a>(&self, tracks: &'a [TrackId]) -> Result<Vec<&'a str>> {
        tracks
            .iter()
            .map(|track| {
                (track.provider() == &self.id && is_video_id(track.raw()))
                    .then(|| track.raw())
                    .ok_or_else(|| ProviderError::NotFound(track.to_string()))
            })
            .collect()
    }

    /// A playlist's id, checked the same way.
    fn playlist_id<'a>(&self, playlist: &'a PlaylistId) -> Result<&'a str> {
        if self.is_mine(playlist.provider(), playlist.raw()) {
            Ok(playlist.raw())
        } else {
            Err(ProviderError::NotFound(playlist.to_string()))
        }
    }

    fn with_catalog(
        resolver: Arc<dyn StreamResolver>,
        catalog: Arc<dyn catalog::CatalogSource>,
    ) -> Self {
        Self {
            id: ProviderId::new(PROVIDER_ID).expect("static id is valid"),
            resolver,
            catalog,
            secrets: Arc::new(MemorySecrets::new()),
            kept: tokio::sync::Mutex::new(Kept::Untried),
            recent: std::sync::Mutex::default(),
            recent_playlists: std::sync::Mutex::default(),
            came_with: std::sync::Mutex::default(),
            cookie_dir: None,
            browser_reader: std::path::PathBuf::from("yt-dlp"),
            browser_wait: browser::WAIT,
        }
    }
}

#[async_trait]
impl Provider for YtMusicProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "YouTube Music"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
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
            .with(Capability::Saving)
    }

    /// What the stream resolver needs: the catalogue needs nothing that
    /// azmusic does not bring along.
    async fn requirements(&self) -> Vec<Requirement> {
        self.resolver.requirements().await
    }

    async fn auth_state(&self) -> AuthState {
        if let Some(account) = self.catalog.account() {
            return AuthState::SignedIn(account);
        }
        if self.catalog.expired() {
            return AuthState::Expired;
        }
        let mut kept = self.kept.lock().await;
        // Someone may have signed in, or the kept sign-in been taken up,
        // while this waited.
        if let Some(account) = self.catalog.account() {
            return AuthState::SignedIn(account);
        }
        if self.catalog.expired() {
            return AuthState::Expired;
        }
        match *kept {
            Kept::Untried => {}
            Kept::Settled => return AuthState::SignedOut,
            Kept::Refused => return AuthState::Expired,
        }
        let header = match self.secrets.load(PROVIDER_ID).await {
            Ok(Some(header)) => header,
            Ok(None) => {
                *kept = Kept::Settled;
                return AuthState::SignedOut;
            }
            Err(error) => {
                tracing::warn!(%error, "could not look for a saved sign-in");
                *kept = Kept::Settled;
                return AuthState::SignedOut;
            }
        };
        match self.catalog.sign_in(&header).await {
            Ok(account) => {
                *kept = Kept::Settled;
                AuthState::SignedIn(account)
            }
            Err(ProviderError::AuthExpired | ProviderError::AuthRequired) => {
                *kept = Kept::Refused;
                tracing::warn!("the saved sign-in is no longer accepted");
                AuthState::Expired
            }
            // Most likely there is no network yet. The sign-in is kept and
            // tried again the next time someone asks.
            Err(error) => {
                tracing::warn!(%error, "could not use the saved sign-in yet");
                AuthState::SignedOut
            }
        }
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        // A browser is read first. What it holds for the service is then
        // taken as cookies the user brought are.
        let (credentials, read_from) = match credentials {
            Credentials::Browser(id) => {
                let (browser, header) = self.browser_cookies(&id).await?;
                (Credentials::CookieHeader(header), Some(browser))
            }
            brought => (brought, None),
        };
        let Credentials::CookieHeader(given) = credentials else {
            return Err(ProviderError::Other(
                "YouTube Music is signed in to with the cookies of a browser".into(),
            ));
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let header = cookies::cookie_header(&given, now)
            .map_err(|error| ProviderError::Other(error.to_string()))?;
        // Taken before the service is asked: a kept sign-in still being
        // tried would otherwise come after this one and replace it.
        let mut kept = self.kept.lock().await;
        let account = self
            .catalog
            .sign_in(&header)
            .await
            .map_err(|error| match error {
                ProviderError::AuthExpired | ProviderError::AuthRequired => {
                    ProviderError::Other(match read_from {
                        Some(browser) => format!(
                            "YouTube Music does not take {name}'s cookies as signed in. Sign \
                             in to music.youtube.com in {name} again, then try again.",
                            name = browser.name()
                        ),
                        None => "YouTube Music does not take these cookies as signed in. Sign \
                                 in to music.youtube.com in your browser and export them again."
                            .into(),
                    })
                }
                other => other,
            })?;
        *kept = Kept::Settled;
        // They were another account's, or a session's long past.
        self.recent().clear();
        self.recent_playlists().clear();
        *self.came_with() = None;
        if let Err(error) = self.secrets.save(PROVIDER_ID, &header).await {
            // Signed in all the same, until azmusic closes.
            tracing::warn!(%error, "the sign-in could not be kept for next time");
        }
        Ok(account)
    }

    async fn sign_out(&self) -> Result<()> {
        let mut kept = self.kept.lock().await;
        *kept = Kept::Settled;
        self.catalog.sign_out();
        self.recent().clear();
        self.recent_playlists().clear();
        *self.came_with() = None;
        self.secrets
            .clear(PROVIDER_ID)
            .await
            .map_err(|error| ProviderError::Other(format!("signed out, but {error}")))
    }

    /// A browser that is signed in, read by yt-dlp, or the cookies the
    /// user brings from one.
    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Browser, SignInMethod::Cookies]
    }

    /// The browsers yt-dlp could read that have been used on this
    /// computer. Whether each one's folder of profiles is there is all
    /// that is looked at.
    async fn sign_in_browsers(&self) -> Vec<Browser> {
        // With nowhere private to put what is read, none can be.
        if self.cookie_dir.is_none() {
            return Vec::new();
        }
        let Some((home, config)) = browser::user_dirs() else {
            return Vec::new();
        };
        browser::installed(&home, &config)
            .into_iter()
            .map(|known| Browser {
                id: known.id().to_owned(),
                name: known.name().to_owned(),
            })
            .collect()
    }

    async fn home(&self) -> Result<Page> {
        self.catalog.landing(&self.id, Landing::Home).await
    }

    async fn explore(&self) -> Result<Page> {
        self.catalog.landing(&self.id, Landing::Explore).await
    }

    async fn moods(&self) -> Result<Page> {
        self.catalog.moods(&self.id).await
    }

    async fn category(&self, id: &CategoryId) -> Result<Page> {
        // The id is the parameter the service names the mood or genre by.
        // It came from a reply, by way of the interface, and anything that
        // is not shaped like one goes into no request.
        if id.provider() != &self.id || !moods::is_category_params(id.raw()) {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        self.catalog.category(&self.id, id.raw()).await
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        Ok(self.library_part(section, None).await?.items)
    }

    async fn library_part(
        &self,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart> {
        let part = self.catalog.library(&self.id, section, more).await?;
        let mut items = part.items;
        let listed = items.len();
        let left_out = self
            .recent()
            .settle(section, &mut items, std::time::Instant::now());
        if left_out > 0 {
            tracing::info!(
                left_out,
                "the service still lists songs whose like was taken back here"
            );
        }
        if section == LibrarySection::Playlists {
            self.recent_playlists().settle_library(
                &mut items,
                more.is_none(),
                std::time::Instant::now(),
            );
        }
        tracing::debug!(
            ?section,
            listed,
            shown = items.len(),
            goes_on = part.more.is_some(),
            "read the library"
        );
        Ok(LibraryPart {
            items,
            more: part.more,
        })
    }

    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        let ids = self.video_ids(std::slice::from_ref(track))?;
        self.signed_in()?;
        let answer = self.catalog.rate(ids[0], status).await;
        match &answer {
            Ok(()) => {
                tracing::info!(song = ids[0], ?status, "the service took the rating");
                self.recent()
                    .remember(ids[0], status, std::time::Instant::now());
            }
            Err(error) => {
                tracing::warn!(song = ids[0], ?status, %error, "the service did not take the rating");
            }
        }
        answer
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let playlist = self.playlist_id(playlist)?;
        let ids = self.video_ids(tracks)?;
        self.signed_in()?;
        if ids.is_empty() {
            return Ok(());
        }
        self.catalog.playlist_add(playlist, &ids).await
    }

    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let playlist = self.playlist_id(playlist)?;
        let ids = self.video_ids(tracks)?;
        self.signed_in()?;
        if ids.is_empty() {
            return Ok(());
        }
        self.catalog.playlist_remove(playlist, &ids).await
    }

    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        let title = playlists::title(&new.title)?;
        let description = playlists::description(&new.description)?;
        let ids = self.video_ids(&new.tracks)?;
        self.signed_in()?;
        let answer = self
            .catalog
            .playlist_create(title, description, new.privacy, &ids)
            .await;
        let raw = answer.inspect_err(|error| {
            tracing::warn!(%error, "the service did not make the playlist");
        })?;
        let id = PlaylistId::new(self.id.clone(), raw.as_str()).map_err(|_| {
            ProviderError::Incompatible("YouTube Music did not say which playlist it made".into())
        })?;
        tracing::info!(playlist = %raw, tracks = ids.len(), "the service made the playlist");
        let playlist = Playlist {
            id,
            title: title.to_owned(),
            owner: self.catalog.account().map(|account| account.name),
            track_count: u32::try_from(ids.len()).ok(),
            artwork: azmusic_model::Artwork::default(),
            editable: true,
        };
        self.recent_playlists()
            .made(&playlist, std::time::Instant::now());
        Ok(playlist)
    }

    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let raw = self.own_playlist_id(playlist)?;
        let title = title.map(playlists::title).transpose()?;
        let description = description.map(playlists::description).transpose()?;
        self.signed_in()?;
        if title.is_none() && description.is_none() {
            return Ok(());
        }
        let answer = self.catalog.playlist_edit(raw, title, description).await;
        match &answer {
            Ok(()) => {
                tracing::info!(playlist = %raw, "the service took the playlist's new details");
                if let Some(title) = title {
                    self.recent_playlists()
                        .renamed(raw, title, std::time::Instant::now());
                }
            }
            Err(error) => {
                tracing::warn!(playlist = %raw, %error, "the service did not change the playlist");
            }
        }
        answer
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let raw = self.own_playlist_id(playlist)?;
        self.signed_in()?;
        let answer = self.catalog.playlist_delete(raw).await;
        match &answer {
            Ok(()) => {
                tracing::info!(playlist = %raw, "the service deleted the playlist");
                self.recent_playlists()
                    .deleted(raw, std::time::Instant::now());
            }
            Err(error) => {
                tracing::warn!(playlist = %raw, %error, "the service did not delete the playlist");
            }
        }
        answer
    }

    async fn report_played(&self, track: &TrackId) -> Result<()> {
        let ids = self.video_ids(std::slice::from_ref(track))?;
        self.signed_in()?;
        self.catalog.report_played(ids[0]).await?;
        tracing::debug!(song = ids[0], "told the service the song was played");
        Ok(())
    }

    fn track_url(&self, track: &TrackId) -> Option<String> {
        // An id that is not the service's own shape goes into no address.
        is_video_id(track.raw()).then(|| watch_url(track))
    }

    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        link_target(&self.id, url)
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let text = query.text.trim();
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        if query.filter != Some(SearchFilter::Tracks) {
            return self.catalog.search(&self.id, text, query.filter).await;
        }
        let tracks = self.catalog.search_songs(&self.id, text).await?;
        Ok(SearchResults {
            top: None,
            shelves: vec![Shelf {
                title: "Songs".into(),
                items: tracks.into_iter().map(Item::Track).collect(),
            }],
        })
    }

    async fn search_suggestions(&self, prefix: &str) -> Result<Vec<SearchSuggestion>> {
        if prefix.trim().is_empty() {
            return Ok(Vec::new());
        }
        self.catalog.suggestions(prefix).await
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        // The queue that follows a track starts with the track itself.
        let queue = self.watch_queue(id).await?;
        let track = queue
            .iter()
            .find(|track| &track.id == id)
            .cloned()
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        *self.came_with() = Some(CameWith {
            song: id.clone(),
            queue,
            when: std::time::Instant::now(),
        });
        Ok(track)
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        // An album's page is a browse page whose id starts this way.
        if !self.is_mine(id.provider(), id.raw()) || !id.raw().starts_with("MPREb_") {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        self.catalog.album(id).await
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        self.catalog.artist(id).await
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        let (mut playlist, mut tracks) = self.catalog.playlist(id).await?;
        // The same list as the library's part of that name, with the same
        // lag.
        let liked = id.raw() == "LM";
        if liked {
            for track in &mut tracks {
                track.like = LikeStatus::Liked;
            }
        }
        let left_out = self
            .recent()
            .settle_tracks(liked, &mut tracks, std::time::Instant::now());
        playlist.track_count = playlist
            .track_count
            .map(|count| count.saturating_sub(u32::try_from(left_out).unwrap_or(u32::MAX)));
        // The liked songs and the like are the service's lists, whatever
        // their page looks like: nothing is added to them as to a
        // playlist, and nobody renames or deletes them.
        if playlists::kept_by_the_service(id.raw()) {
            playlist.editable = false;
        }
        self.recent_playlists()
            .settle_page(&mut playlist, std::time::Instant::now());
        Ok((playlist, tracks))
    }

    async fn lyrics(&self, track: &TrackId) -> Result<Option<azmusic_model::Lyrics>> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        self.catalog.lyrics(track.raw()).await
    }

    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
        if id.provider() != &self.id || !is_show_id(id.raw()) {
            return Err(ProviderError::NotFound(id.to_string()));
        }
        self.catalog.podcast(id).await
    }

    async fn comments(&self, track: &TrackId, more: Option<&str>) -> Result<Comments> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        let token = match more {
            // What comes back from outside is only sent on if it could be
            // a token of the service's.
            Some(more) if comments::is_token(more) => more.to_owned(),
            Some(_) => {
                return Err(ProviderError::Other(
                    "those comments can no longer be continued".into(),
                ));
            }
            None => comments::first_token(track.raw()),
        };
        self.catalog.comments(&token).await
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        let mut seen = std::collections::HashSet::from([seed.clone()]);
        // Taken, so that the radio asked for next time is a new one.
        let came_with = self
            .came_with()
            .take()
            .filter(|came| &came.song == seed && came.when.elapsed() < COMES_WITH);
        let queue = match came_with {
            Some(came) => came.queue,
            None => self.watch_queue(seed).await?,
        };
        Ok(queue
            .into_iter()
            // The seed comes first in the reply, and a track can turn up
            // twice in a long queue.
            .filter(|track| seen.insert(track.id.clone()))
            .collect())
    }

    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        if track.provider() != &self.id || !is_video_id(track.raw()) {
            return Err(ProviderError::NotFound(track.to_string()));
        }
        // The file lasts as long as the call, and is removed however the
        // call ends.
        let (_cookies, options) = self.for_resolver(options).await;
        let stream = self.resolver.resolve(track, &options).await?;
        Ok(Playback::Stream(stream))
    }

    fn save_notice(&self) -> Option<String> {
        Some(
            "Saving a song from YouTube Music asks YouTube as your account, even with \
             \"Fetch audio with my sign-in\" switched off. It needs no paid plan. Saving \
             very many songs in a short time can get an account blocked for a while."
                .to_owned(),
        )
    }

    fn account_streams(&self) -> Option<String> {
        Some(
            "Gives your YouTube Music cookies to yt-dlp for each song. Needed for what only \
             Premium members may hear, and when YouTube asks for proof that you are not a bot."
                .to_owned(),
        )
    }

    /// An episode of a podcast is a track, and is saved like one.
    ///
    /// A song is saved as the account, always: only somebody signed in
    /// saves, and the sign-in goes to the resolver whatever
    /// [`ResolveOptions::as_account`] says, which is the listener's choice
    /// for streams. [`Self::save_notice`] is what tells them.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<SavedFile> {
        if track.id.provider() != &self.id || !is_video_id(track.id.raw()) {
            return Err(ProviderError::NotFound(track.id.to_string()));
        }
        self.signed_in()?;
        let as_account = ResolveOptions {
            as_account: true,
            ..options.clone()
        };
        let (cookies, options) = self.for_resolver(&as_account).await;
        if cookies.is_none() {
            // Why is in the log. Asking as nobody is not what was agreed
            // to, and is what gets an address refused.
            return Err(ProviderError::Other(
                "the sign-in could not be handed to yt-dlp, so the song was not saved".into(),
            ));
        }
        let audio = self.resolver.download(&track.id, target, &options).await?;
        // The sign-in has done its part.
        drop(cookies);
        if !target.holds(&audio) {
            return Err(ProviderError::Other(
                "the song was not saved where it was to go".into(),
            ));
        }
        // Whoever gives up waiting for the cover gives up the whole.
        let mut unkept = Unkept(Some(audio.clone()));
        let cover = cover::save(&track.artwork, target).await;
        unkept.0 = None;
        Ok(SavedFile {
            audio,
            cover,
            note: None,
        })
    }
}

/// A file that was written, removed again when this is dropped with the
/// file still in it.
struct Unkept(Option<std::path::PathBuf>);

impl Drop for Unkept {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use azmusic_provider::StreamDescriptor;
    use azmusic_provider::testkit::{check_account, check_conformance};

    use super::*;

    /// A resolver that answers without running anything.
    struct StubResolver;

    #[async_trait]
    impl StreamResolver for StubResolver {
        fn name(&self) -> &str {
            "stub"
        }

        async fn resolve(&self, track: &TrackId, _: &ResolveOptions) -> Result<StreamDescriptor> {
            Ok(StreamDescriptor::from_url(format!(
                "https://stream.example/{}",
                track.raw()
            )))
        }
    }

    /// What the stub service remembers of its one account.
    #[derive(Debug, Default)]
    struct StubState {
        signed_in: bool,
        /// The cookie header of whoever is signed in.
        signed_in_with: String,
        /// Told when a sign-in with the cookies `good-slow` is tried, and
        /// what that sign-in then waits for.
        slow: Arc<(tokio::sync::Notify, tokio::sync::Notify)>,
        expired: bool,
        liked: Vec<String>,
        /// The tracks on the one playlist the account may edit.
        own: Vec<String>,
        /// Every cookie header a sign-in was tried with.
        offered: Vec<String>,
        /// The parameter of every mood or genre that was asked for.
        categories: Vec<String>,
        /// The playlists the account made: id, the title each was made
        /// with, and its tracks.
        made: Vec<(String, String, Vec<String>)>,
        /// Every change to a playlist's details the service was asked
        /// for: id, title, description.
        edits: Vec<(String, Option<String>, Option<String>)>,
        /// The playlists the service was asked to delete.
        deleted: Vec<String>,
        /// The tracks the service was told were played.
        played: Vec<String>,
        /// Every token comments were asked for with.
        tokens: Vec<String>,
        /// Every track the queue after it was asked for.
        queues: Vec<String>,
    }

    /// A catalogue that answers from memory.
    #[derive(Debug, Default)]
    struct StubCatalog(std::sync::Mutex<StubState>);

    impl StubCatalog {
        fn state(&self) -> std::sync::MutexGuard<'_, StubState> {
            self.0.lock().unwrap()
        }
    }

    /// The id of the playlist the stub account may edit.
    const OWN_PLAYLIST: &str = "PLown";

    #[async_trait]
    impl catalog::CatalogSource for StubCatalog {
        async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>> {
            let known = [
                ("dQw4w9WgXcQ", "Paper Lanterns"),
                ("abcdefghijk", "Low Tide"),
            ];
            Ok(known
                .into_iter()
                .filter(|(_, title)| title.to_lowercase().contains(&text.to_lowercase()))
                .map(|(raw, title)| stub_track(provider, raw, title))
                .collect())
        }

        /// The track asked about, two that follow it, and the first of
        /// those again, as a long queue from the service can repeat itself.
        async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>> {
            self.state().queues.push(video_id.to_owned());
            if video_id == "unknownVideo" {
                return Ok(vec![stub_track(provider, "abcdefghijk", "Low Tide")]);
            }
            Ok(vec![
                stub_track(provider, video_id, "The seed"),
                stub_track(provider, "abcdefghijk", "Low Tide"),
                stub_track(provider, "zyxwvutsrqp", "High Tide"),
                stub_track(provider, "abcdefghijk", "Low Tide"),
            ])
        }
        /// Made-up words for one track and none for any other.
        async fn lyrics(&self, video_id: &str) -> Result<Option<azmusic_model::Lyrics>> {
            Ok((video_id == "dQw4w9WgXcQ").then(|| azmusic_model::Lyrics {
                body: azmusic_model::LyricsBody::Plain("one\ntwo".to_owned()),
                source: "Source: A stub".to_owned(),
            }))
        }

        async fn search(
            &self,
            provider: &ProviderId,
            _text: &str,
            filter: Option<SearchFilter>,
        ) -> Result<SearchResults> {
            let album = Item::Album(stub_album(provider));
            let track = Item::Track(stub_track(provider, "dQw4w9WgXcQ", "Paper Lanterns"));
            Ok(match filter {
                None => SearchResults {
                    top: Some(Item::Artist(stub_artist(provider))),
                    shelves: vec![Shelf {
                        title: String::new(),
                        items: vec![album, track],
                    }],
                },
                Some(SearchFilter::Podcasts) => SearchResults {
                    top: None,
                    shelves: vec![Shelf {
                        title: "Podcasts".into(),
                        items: vec![Item::Podcast(stub_show(provider))],
                    }],
                },
                Some(SearchFilter::Episodes) => SearchResults {
                    top: None,
                    shelves: vec![Shelf {
                        title: "Episodes".into(),
                        items: vec![Item::Episode(stub_episode(provider))],
                    }],
                },
                Some(_) => SearchResults {
                    top: None,
                    shelves: vec![Shelf {
                        title: "Albums".into(),
                        items: vec![album],
                    }],
                },
            })
        }

        /// What was typed, completed two ways. Asked for nothing, it
        /// fails, as the provider must not ask.
        async fn suggestions(&self, typed: &str) -> Result<Vec<SearchSuggestion>> {
            if typed.trim().is_empty() {
                return Err(ProviderError::Other("asked to complete nothing".into()));
            }
            Ok(["s", " live"]
                .into_iter()
                .map(|rest| SearchSuggestion::marking(format!("{typed}{rest}"), typed))
                .collect())
        }

        async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
            let show = Podcast {
                id: id.clone(),
                ..stub_show(id.provider())
            };
            Ok((show, vec![stub_episode(id.provider())]))
        }

        /// Two comments for the first token of any song and two more for
        /// the token those give. Every token asked with is noted.
        async fn comments(&self, token: &str) -> Result<Comments> {
            self.state().tokens.push(token.to_owned());
            let comment = |id: &str| azmusic_model::Comment {
                id: id.to_owned(),
                author: "@someone".into(),
                author_avatar: None,
                by_artist: false,
                text: "Made up.".into(),
                published: "1 day ago".into(),
                likes: String::new(),
                replies: String::new(),
            };
            Ok(if token == "next" {
                Comments {
                    total: None,
                    comments: vec![comment("c"), comment("d")],
                    more: None,
                }
            } else {
                Comments {
                    total: Some("4".into()),
                    comments: vec![comment("a"), comment("b")],
                    more: Some("next".into()),
                }
            })
        }

        async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
            let provider = id.provider();
            Ok((
                stub_album(provider),
                vec![stub_track(provider, "dQw4w9WgXcQ", "Paper Lanterns")],
            ))
        }

        async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
            Ok((stub_artist(id.provider()), Page::default()))
        }

        async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
            // One the account made opens at once, still under the title
            // it was made with: the stub's pages lag as the service's do.
            let made = self
                .state()
                .made
                .iter()
                .find(|(raw, _, _)| raw == id.raw())
                .cloned();
            if let Some((_, title, tracks)) = made {
                let playlist = Playlist {
                    id: id.clone(),
                    title,
                    owner: None,
                    track_count: u32::try_from(tracks.len()).ok(),
                    artwork: azmusic_model::Artwork::default(),
                    editable: true,
                };
                let tracks = tracks
                    .iter()
                    .map(|raw| stub_track(id.provider(), raw, "Mine"))
                    .collect();
                return Ok((playlist, tracks));
            }
            let own = id.raw() == OWN_PLAYLIST;
            let playlist = Playlist {
                id: id.clone(),
                title: "Evening".into(),
                owner: None,
                track_count: Some(1),
                artwork: azmusic_model::Artwork::default(),
                // The liked songs come with the look of a list to edit,
                // to see that the provider knows better.
                editable: own || id.raw() == "LM",
            };
            let tracks = if own {
                self.state()
                    .own
                    .iter()
                    .map(|raw| stub_track(id.provider(), raw, "Mine"))
                    .collect()
            } else {
                vec![stub_track(id.provider(), "abcdefghijk", "Low Tide")]
            };
            Ok((playlist, tracks))
        }

        async fn landing(&self, provider: &ProviderId, which: Landing) -> Result<Page> {
            Ok(Page {
                title: format!("{which:?}"),
                shelves: vec![Shelf {
                    title: "Picks".into(),
                    items: vec![Item::Album(stub_album(provider))],
                }],
            })
        }

        async fn library(
            &self,
            provider: &ProviderId,
            section: LibrarySection,
            more: Option<&str>,
        ) -> Result<LibraryPart> {
            let state = self.state();
            if !state.signed_in {
                return Err(ProviderError::AuthRequired);
            }
            if more.is_some() {
                return Err(ProviderError::NotFound("the rest of it".into()));
            }
            let items = match section {
                LibrarySection::Playlists => vec![Item::Playlist(Playlist {
                    id: PlaylistId::new(provider.clone(), OWN_PLAYLIST).unwrap(),
                    title: "Mine".into(),
                    owner: None,
                    track_count: None,
                    artwork: azmusic_model::Artwork::default(),
                    editable: false,
                })],
                LibrarySection::Liked => state
                    .liked
                    .iter()
                    .map(|raw| Item::Track(stub_track(provider, raw, "Liked")))
                    .collect(),
                LibrarySection::Albums => vec![Item::Album(stub_album(provider))],
                LibrarySection::Artists => vec![Item::Artist(stub_artist(provider))],
                LibrarySection::Tracks | LibrarySection::History | LibrarySection::Uploads => {
                    vec![Item::Track(stub_track(provider, "abcdefghijk", "Low Tide"))]
                }
                LibrarySection::Podcasts => vec![Item::Podcast(stub_show(provider))],
            };
            Ok(LibraryPart { items, more: None })
        }

        async fn moods(&self, provider: &ProviderId) -> Result<Page> {
            moods::parse_moods(provider, include_str!("fixtures/moods.json"))
        }

        async fn category(&self, provider: &ProviderId, params: &str) -> Result<Page> {
            self.state().categories.push(params.to_owned());
            moods::parse_category(provider, include_str!("fixtures/moods_category.json"))
        }

        async fn rate(&self, video_id: &str, status: LikeStatus) -> Result<()> {
            let mut state = self.state();
            state.liked.retain(|liked| liked != video_id);
            if status == LikeStatus::Liked {
                state.liked.push(video_id.to_owned());
            }
            Ok(())
        }

        async fn playlist_add(&self, playlist: &str, video_ids: &[&str]) -> Result<()> {
            assert_eq!(playlist, OWN_PLAYLIST);
            self.state()
                .own
                .extend(video_ids.iter().map(|id| (*id).to_owned()));
            Ok(())
        }

        async fn playlist_remove(&self, playlist: &str, video_ids: &[&str]) -> Result<()> {
            assert_eq!(playlist, OWN_PLAYLIST);
            self.state()
                .own
                .retain(|kept| !video_ids.contains(&kept.as_str()));
            Ok(())
        }

        async fn playlist_create(
            &self,
            title: &str,
            _description: &str,
            _privacy: azmusic_provider::PlaylistPrivacy,
            video_ids: &[&str],
        ) -> Result<String> {
            let mut state = self.state();
            let raw = format!("PLmade{}", state.made.len() + 1);
            let tracks = video_ids.iter().map(|id| (*id).to_owned()).collect();
            state.made.push((raw.clone(), title.to_owned(), tracks));
            Ok(raw)
        }

        async fn playlist_edit(
            &self,
            playlist: &str,
            title: Option<&str>,
            description: Option<&str>,
        ) -> Result<()> {
            self.state().edits.push((
                playlist.to_owned(),
                title.map(str::to_owned),
                description.map(str::to_owned),
            ));
            Ok(())
        }

        async fn playlist_delete(&self, playlist: &str) -> Result<()> {
            self.state().deleted.push(playlist.to_owned());
            Ok(())
        }

        async fn report_played(&self, video_id: &str) -> Result<()> {
            self.state().played.push(video_id.to_owned());
            Ok(())
        }

        /// Takes any header whose signing cookie is `good`, has no network
        /// for one whose is `offline`, and refuses the rest.
        async fn sign_in(&self, cookie_header: &str) -> Result<Account> {
            self.state().offered.push(cookie_header.to_owned());
            if cookie_header.starts_with("SAPISID=good-slow") {
                let slow = self.state().slow.clone();
                slow.0.notify_one();
                slow.1.notified().await;
            }
            let mut state = self.state();
            if cookie_header.starts_with("SAPISID=offline") {
                return Err(ProviderError::Network("no network".into()));
            }
            if !cookie_header.starts_with("SAPISID=good") {
                return Err(ProviderError::AuthExpired);
            }
            state.signed_in = true;
            state.signed_in_with = cookie_header.to_owned();
            state.expired = false;
            Ok(stub_account())
        }

        fn sign_out(&self) {
            let mut state = self.state();
            state.signed_in = false;
            state.expired = false;
        }

        fn account(&self) -> Option<Account> {
            self.state().signed_in.then(stub_account)
        }

        fn expired(&self) -> bool {
            self.state().expired
        }
    }

    fn stub_account() -> Account {
        Account {
            name: "Nadia".into(),
            avatar_url: None,
            premium: None,
        }
    }

    /// Cookies the stub takes as signed in, as a browser would export them.
    fn good_cookies() -> Credentials {
        Credentials::CookieHeader("SID=session; SAPISID=good".into())
    }

    fn stub_album(provider: &ProviderId) -> Album {
        Album {
            id: AlbumId::new(provider.clone(), "MPREb_album").unwrap(),
            title: "Lanterns".into(),
            artists: Vec::new(),
            year: Some(2020),
            artwork: azmusic_model::Artwork::default(),
        }
    }

    fn stub_artist(provider: &ProviderId) -> Artist {
        Artist {
            id: ArtistId::new(provider.clone(), "UCartist").unwrap(),
            name: "Nadia Rowe".into(),
            artwork: azmusic_model::Artwork::default(),
        }
    }

    fn stub_show(provider: &ProviderId) -> Podcast {
        Podcast {
            id: PodcastId::new(provider.clone(), "MPSPPLshow").unwrap(),
            title: "Signal and Noise".into(),
            author: Some("Vale & Finch".into()),
            description: None,
            artwork: azmusic_model::Artwork::default(),
            subscribed: false,
        }
    }

    fn stub_episode(provider: &ProviderId) -> Episode {
        Episode {
            track: stub_track(provider, "episode0001", "The first one"),
            published: Some("2d ago".into()),
            description: None,
        }
    }

    fn stub_track(provider: &ProviderId, raw: &str, title: &str) -> Track {
        Track {
            id: TrackId::new(provider.clone(), raw).unwrap(),
            title: title.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: azmusic_model::Artwork::default(),
            explicit: false,
            like: azmusic_model::LikeStatus::Indifferent,
        }
    }

    fn offline_provider() -> YtMusicProvider {
        YtMusicProvider::with_catalog(Arc::new(StubResolver), Arc::new(StubCatalog::default()))
    }

    #[tokio::test]
    async fn conforms_to_the_provider_rules() {
        let provider = offline_provider();
        let known: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        check_conformance(&provider, &known).await;
        check_account(&provider, good_cookies(), &known).await;
    }

    #[tokio::test]
    async fn a_mood_is_asked_for_by_the_parameter_its_button_carried() {
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone());
        assert!(provider.capabilities().has(Capability::Moods));

        let list = provider.moods().await.unwrap();
        let Some(Item::Category(chill)) = list.shelves[0].items.first() else {
            panic!("a mood");
        };
        let page = provider.category(&chill.id).await.unwrap();
        assert_eq!(page.title, "Chill");
        assert_eq!(catalog.state().categories, ["ggMPOg1uX1JOQWZFeDByc2Jm"]);

        // Anything that is not shaped like such a parameter, or is another
        // provider's, is not asked for at all.
        for bad in [
            "ytmusic:x",
            "ytmusic:ggMPOg1uX1JO\",\"context\":{}",
            "ytmusic:ggMPOg1uX1JO&continuation=abc",
            "ytmusic:../FEmusic_home",
            "fake:ggMPOg1uX1JOQWZFeDByc2Jm",
        ] {
            let id: CategoryId = bad.parse().unwrap();
            assert!(
                matches!(
                    provider.category(&id).await,
                    Err(ProviderError::NotFound(_))
                ),
                "{bad}"
            );
        }
        assert_eq!(catalog.state().categories.len(), 1);
    }

    #[tokio::test]
    async fn what_the_resolver_needs_is_what_the_provider_needs() {
        // The stand-in resolver needs nothing.
        assert_eq!(offline_provider().requirements().await, Vec::new());
        // yt-dlp, where there is none: said to be missing, with deno.
        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let resolver = YtDlpResolver::new().with_program("/nonexistent/yt-dlp");
        let provider =
            YtMusicProvider::with_catalog(Arc::new(resolver), Arc::new(StubCatalog::default()));
        let needs = provider.requirements().await;
        azmusic_provider::testkit::check_requirements(&needs);
        let names: Vec<&str> = needs.iter().map(|need| need.name.as_str()).collect();
        assert_eq!(names[0], "yt-dlp");
        assert_eq!(needs[0].state, azmusic_provider::RequirementState::Missing);
        assert_eq!(needs.len(), 2, "{names:?}");
    }

    /// A track with a cover at `cover`, and somewhere to save it.
    fn to_save(folder: &std::path::Path, raw: &str, cover: &str) -> (Track, SaveTarget) {
        std::fs::create_dir_all(folder).unwrap();
        let track = Track {
            artwork: azmusic_model::Artwork(vec![azmusic_model::Thumbnail {
                url: cover.to_owned(),
                width: Some(544),
                height: Some(544),
            }]),
            ..stub_track(
                &ProviderId::new(PROVIDER_ID).unwrap(),
                raw,
                "../A title/$HOME",
            )
        };
        (track, SaveTarget::new(folder, "abc").unwrap())
    }

    #[tokio::test]
    async fn a_song_is_saved_as_the_account_whatever_streams_are_asked_as() {
        let scratch = browser::tests::Scratch::new("save-as-account");
        let cookie_dir = scratch.0.join("cookies");
        let resolver = Arc::new(Watching::default());
        let provider =
            YtMusicProvider::with_catalog(resolver.clone(), Arc::new(StubCatalog::default()))
                .with_cookie_dir(&cookie_dir);
        // The cover's address is not one to fetch from: the song is saved
        // all the same, without one.
        let (track, target) = to_save(&scratch.private(), "dQw4w9WgXcQ", "file:///etc/passwd");
        let as_account = ResolveOptions {
            as_account: true,
            ..ResolveOptions::default()
        };
        assert!(provider.save_notice().is_some());

        // Nobody signed in: nothing is asked for and nothing written.
        for options in [&ResolveOptions::default(), &as_account] {
            assert!(matches!(
                provider.save(&track, &target, options).await,
                Err(ProviderError::AuthRequired)
            ));
        }
        assert!(resolver.seen.lock().unwrap().is_empty());
        assert_eq!(scratch.left_behind(), 0);

        provider.sign_in(good_cookies()).await.unwrap();
        let last = || resolver.seen.lock().unwrap().last().cloned().unwrap();

        // With the sign-in, though streams are not asked for with it.
        let saved = provider
            .save(&track, &target, &ResolveOptions::default())
            .await
            .unwrap();
        assert_eq!(saved.audio, target.audio("webm").unwrap());
        assert_eq!(saved.cover, None);
        assert!(saved.audio.exists());
        let (path, mode, text) = last().expect("a cookies file");
        assert!(path.starts_with(&cookie_dir));
        assert_eq!(mode, 0o600);
        assert!(text.contains("\tSAPISID\tgood\n"));
        assert_eq!(std::fs::read_dir(&cookie_dir).unwrap().count(), 0);

        provider.save(&track, &target, &as_account).await.unwrap();
        assert!(last().is_some());
        assert_eq!(std::fs::read_dir(&cookie_dir).unwrap().count(), 0);

        // Gone after a save that failed, too.
        let (refused, target) = to_save(&scratch.private(), "refused0000", "");
        assert!(provider.save(&refused, &target, &as_account).await.is_err());
        assert!(last().is_some());
        assert_eq!(std::fs::read_dir(&cookie_dir).unwrap().count(), 0);

        // What is no track of the service's reaches no resolver.
        let calls = resolver.seen.lock().unwrap().len();
        for id in ["ytmusic:--exec=rm", "local:dQw4w9WgXcQ"] {
            let other = Track {
                id: id.parse().unwrap(),
                ..track.clone()
            };
            assert!(matches!(
                provider.save(&other, &target, &as_account).await,
                Err(ProviderError::NotFound(_))
            ));
        }
        assert_eq!(resolver.seen.lock().unwrap().len(), calls);
    }

    #[tokio::test]
    async fn a_save_given_up_while_its_cover_is_fetched_leaves_nothing() {
        let scratch = browser::tests::Scratch::new("save-given-up");
        // Something that takes the call and never says a word.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cover = format!("https://{}/cover", silent.local_addr().unwrap());
        let (track, target) = to_save(&scratch.private(), "dQw4w9WgXcQ", &cover);
        let provider = YtMusicProvider::with_catalog(
            Arc::new(Watching::default()),
            Arc::new(StubCatalog::default()),
        )
        .with_cookie_dir(scratch.0.join("cookies"));
        provider.sign_in(good_cookies()).await.unwrap();
        let options = ResolveOptions::default();
        let called = async {
            silent.accept().await.unwrap();
            assert!(target.audio("webm").unwrap().exists());
        };
        tokio::select! {
            _ = provider.save(&track, &target, &options) => panic!("nobody answered"),
            () = called => {}
        }
        assert_eq!(scratch.left_behind(), 0);
    }

    /// A resolver that notes the cookies file it was given, as it was
    /// during the call.
    #[derive(Default)]
    struct Watching {
        seen: std::sync::Mutex<Vec<Option<(std::path::PathBuf, u32, String)>>>,
    }

    impl Watching {
        fn note(&self, track: &TrackId, options: &ResolveOptions) -> Result<()> {
            use std::os::unix::fs::PermissionsExt;
            let seen = options.cookies_file.as_ref().map(|path| {
                let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
                (path.clone(), mode, std::fs::read_to_string(path).unwrap())
            });
            self.seen.lock().unwrap().push(seen);
            if track.raw() == "refused0000" {
                return Err(ProviderError::AuthRequired);
            }
            Ok(())
        }
    }

    #[async_trait]
    impl StreamResolver for Watching {
        fn name(&self) -> &str {
            "watching"
        }

        async fn resolve(
            &self,
            track: &TrackId,
            options: &ResolveOptions,
        ) -> Result<StreamDescriptor> {
            self.note(track, options)?;
            Ok(StreamDescriptor::from_url("https://stream.example/a"))
        }

        async fn download(
            &self,
            track: &TrackId,
            target: &SaveTarget,
            options: &ResolveOptions,
        ) -> Result<std::path::PathBuf> {
            self.note(track, options)?;
            let audio = target.audio("webm").unwrap();
            std::fs::write(&audio, "sound").unwrap();
            Ok(audio)
        }
    }

    #[tokio::test]
    async fn the_sign_in_reaches_the_resolver_only_when_asked_for_and_only_for_the_call() {
        let dir = std::env::temp_dir().join(format!("azmusic-streams-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let resolver = Arc::new(Watching::default());
        let provider =
            YtMusicProvider::with_catalog(resolver.clone(), Arc::new(StubCatalog::default()))
                .with_cookie_dir(&dir);
        let track: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        let refused: TrackId = "ytmusic:refused0000".parse().unwrap();
        let as_account = ResolveOptions {
            as_account: true,
            ..ResolveOptions::default()
        };
        let last = || resolver.seen.lock().unwrap().last().cloned().unwrap();
        let left_behind = || std::fs::read_dir(&dir).map_or(0, Iterator::count);

        // Nobody is signed in: there is nothing to hand over.
        provider.playback(&track, &as_account).await.unwrap();
        assert_eq!(last(), None);

        provider.sign_in(good_cookies()).await.unwrap();

        // Signed in, but not asked to: the resolver is told nothing.
        provider
            .playback(&track, &ResolveOptions::default())
            .await
            .unwrap();
        assert_eq!(last(), None);

        // Asked to: a private file, there for the call and gone after it.
        provider.playback(&track, &as_account).await.unwrap();
        let (path, mode, text) = last().expect("a cookies file");
        assert!(path.starts_with(&dir));
        assert_eq!(mode, 0o600);
        assert!(text.contains("\tSAPISID\tgood\n") && text.contains("\tSID\tsession\n"));
        assert!(!path.exists());
        assert_eq!(left_behind(), 0);

        // Gone after a call that failed, too.
        assert!(provider.playback(&refused, &as_account).await.is_err());
        let (path, ..) = last().expect("a cookies file");
        assert!(!path.exists());
        assert_eq!(left_behind(), 0);

        // Signed out again: nothing to hand over.
        provider.sign_out().await.unwrap();
        provider.playback(&track, &as_account).await.unwrap();
        assert_eq!(last(), None);

        // With nowhere to put the file, the stream is asked for as nobody.
        let nowhere =
            YtMusicProvider::with_catalog(resolver.clone(), Arc::new(StubCatalog::default()));
        nowhere.sign_in(good_cookies()).await.unwrap();
        nowhere.playback(&track, &as_account).await.unwrap();
        assert_eq!(last(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_browsers_cookies_sign_in_and_only_youtubes_are_kept() {
        use browser::tests::{READS_A_SIGNED_IN_BROWSER, Scratch};

        let _alone = requirements::ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("provider");
        let secrets = Arc::new(MemorySecrets::new());
        let catalog = Arc::new(StubCatalog::default());
        let mut provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone())
            .with_secrets(secrets.clone())
            .with_cookie_dir(scratch.private());
        provider.browser_reader = scratch.yt_dlp(READS_A_SIGNED_IN_BROWSER);
        let from = |id: &str| Credentials::Browser(id.to_owned());

        // What is not one of the browsers never reaches a command line.
        for id in ["netscape", "firefox:/etc", "--exec=rm", ""] {
            assert!(provider.sign_in(from(id)).await.is_err(), "{id}");
        }
        assert_eq!(scratch.asked(), Vec::<String>::new(), "nothing was run");

        let account = provider.sign_in(from("firefox")).await.unwrap();
        assert_eq!(account, stub_account());
        assert_eq!(
            scratch.asked()[..3],
            ["--ignore-config", "--cookies-from-browser", "firefox"]
        );
        // The service was offered YouTube's cookies and no others, and
        // those are what is kept.
        let offered = catalog.state().offered.clone();
        assert_eq!(offered, ["SAPISID=good; SID=session"]);
        let kept = secrets.load(PROVIDER_ID).await.unwrap().unwrap();
        assert_eq!(kept, "SAPISID=good; SID=session");
        assert_eq!(scratch.left_behind(), 0);
        provider.sign_out().await.unwrap();

        // A browser that is not signed in: said so, by name, and the
        // service is asked nothing.
        provider.browser_reader = scratch.yt_dlp(
            "printf '# Netscape HTTP Cookie File\\n.youtube.com\\tTRUE\\t/\\tTRUE\\t0\\tPREF\\thunter2\\n' > \"$jar\"\n\
             exit 2",
        );
        let error = provider.sign_in(from("vivaldi")).await.unwrap_err();
        let said = error.to_string();
        assert!(said.contains("Vivaldi is not signed in"), "{said}");
        assert!(!said.contains("hunter2"));
        assert_eq!(catalog.state().offered.len(), 1);
        assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
        assert_eq!(scratch.left_behind(), 0);

        // Cookies the service no longer takes: the browser is named.
        provider.browser_reader = scratch.yt_dlp(
            "printf '# Netscape HTTP Cookie File\\n.youtube.com\\tTRUE\\t/\\tTRUE\\t0\\tSAPISID\\tstale\\n' > \"$jar\"\n\
             exit 2",
        );
        let error = provider.sign_in(from("firefox")).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("does not take Firefox's cookies"),
            "{error}"
        );
        assert_eq!(scratch.left_behind(), 0);

        // With nowhere private to put what is read, nothing is run.
        let mut nowhere =
            YtMusicProvider::with_catalog(Arc::new(StubResolver), Arc::new(StubCatalog::default()));
        nowhere.browser_reader = scratch.yt_dlp("exit 2");
        let _ = std::fs::remove_file(scratch.0.join("asked"));
        assert!(nowhere.sign_in(from("firefox")).await.is_err());
        assert_eq!(scratch.asked(), Vec::<String>::new());
        assert_eq!(nowhere.sign_in_browsers().await, Vec::new());
    }

    #[tokio::test]
    async fn a_sign_in_is_kept_and_used_by_the_next_run() {
        let secrets = Arc::new(MemorySecrets::new());
        let provider = offline_provider().with_secrets(secrets.clone());
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        provider.sign_in(good_cookies()).await.unwrap();
        // The header is kept as it is sent: the signing cookie first.
        let kept = secrets.load(PROVIDER_ID).await.unwrap().unwrap();
        assert_eq!(kept, "SAPISID=good; SID=session");

        // The next run starts signed out and finds the sign-in.
        let next = offline_provider().with_secrets(secrets.clone());
        assert_eq!(next.auth_state().await, AuthState::SignedIn(stub_account()));

        next.sign_out().await.unwrap();
        assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
        assert_eq!(next.auth_state().await, AuthState::SignedOut);
    }

    /// Lets everything else go as far as it can, and then the slow
    /// sign-in through.
    async fn let_the_slow_one_through(catalog: &StubCatalog) {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        let slow = catalog.state().slow.clone();
        slow.1.notify_one();
    }

    #[tokio::test]
    async fn a_kept_sign_in_restored_late_does_not_replace_a_newer_one() {
        let secrets = Arc::new(MemorySecrets::new());
        let kept = "SAPISID=good-slow; SID=old";
        secrets.save(PROVIDER_ID, kept).await.unwrap();
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone())
            .with_secrets(secrets.clone());
        let slow = catalog.state().slow.clone();
        let meanwhile = async {
            slow.0.notified().await;
            tokio::join!(
                provider.sign_in(good_cookies()),
                // Someone else asks while the kept one is still tried.
                provider.auth_state(),
                let_the_slow_one_through(&catalog),
            )
        };
        let (_, (signed_in, asked, ())) = tokio::join!(provider.auth_state(), meanwhile);
        signed_in.unwrap();
        assert_eq!(asked, AuthState::SignedIn(stub_account()));

        // The one the user made is used, and is the one kept.
        let newer = "SAPISID=good; SID=session";
        assert_eq!(catalog.state().signed_in_with, newer);
        let kept = secrets.load(PROVIDER_ID).await.unwrap();
        assert_eq!(kept.as_deref(), Some(newer));
    }

    #[tokio::test]
    async fn signing_out_ends_a_sign_in_that_is_on_its_way() {
        // Of the two ways one can be, the user's own and the kept one.
        for restored in [false, true] {
            let secrets = Arc::new(MemorySecrets::new());
            let cookies = "SAPISID=good-slow; SID=old";
            if restored {
                secrets.save(PROVIDER_ID, cookies).await.unwrap();
            }
            let catalog = Arc::new(StubCatalog::default());
            let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone())
                .with_secrets(secrets.clone());
            let slow = catalog.state().slow.clone();
            let coming = async {
                if restored {
                    provider.auth_state().await;
                } else {
                    let given = Credentials::CookieHeader(cookies.into());
                    provider.sign_in(given).await.unwrap();
                }
            };
            let leaving = async {
                slow.0.notified().await;
                tokio::join!(provider.sign_out(), let_the_slow_one_through(&catalog)).0
            };
            let ((), left) = tokio::join!(coming, leaving);
            left.unwrap();
            assert_eq!(provider.auth_state().await, AuthState::SignedOut);
            assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn a_kept_sign_in_the_service_refuses_has_expired() {
        let secrets = Arc::new(MemorySecrets::new());
        secrets.save(PROVIDER_ID, "SAPISID=stale;").await.unwrap();
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone())
            .with_secrets(secrets.clone());
        assert_eq!(provider.auth_state().await, AuthState::Expired);
        // It stays that way, without being tried again and again.
        assert_eq!(provider.auth_state().await, AuthState::Expired);
        assert_eq!(catalog.state().offered.len(), 1);
        // Signing in afresh still works.
        provider.sign_in(good_cookies()).await.unwrap();
        assert!(matches!(
            provider.auth_state().await,
            AuthState::SignedIn(_)
        ));
    }

    #[tokio::test]
    async fn a_kept_sign_in_is_tried_again_after_a_network_failure() {
        let secrets = Arc::new(MemorySecrets::new());
        secrets.save(PROVIDER_ID, "SAPISID=offline;").await.unwrap();
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone())
            .with_secrets(secrets.clone());
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        assert_eq!(catalog.state().offered.len(), 2);
        // And the sign-in is still kept for when the network is back.
        assert!(secrets.load(PROVIDER_ID).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn what_is_not_cookies_is_refused_before_anything_is_sent() {
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone());
        for given in [
            Credentials::CookieHeader("hunter2".into()),
            Credentials::CookieHeader("SID=session".into()),
            Credentials::Token("hunter2".into()),
        ] {
            let error = provider.sign_in(given).await.unwrap_err();
            assert!(!error.to_string().contains("hunter2"));
        }
        assert!(catalog.state().offered.is_empty());

        // Cookies the service does not take as signed in say what to do.
        let refused = Credentials::CookieHeader("SAPISID=stale; SID=x".into());
        let error = provider.sign_in(refused).await.unwrap_err();
        assert!(error.to_string().contains("export them again"));
    }

    #[tokio::test]
    async fn edits_are_refused_for_ids_that_could_not_be_real() {
        let provider = offline_provider();
        provider.sign_in(good_cookies()).await.unwrap();
        let playlist: PlaylistId = format!("ytmusic:{OWN_PLAYLIST}").parse().unwrap();
        let bad_track: TrackId = "ytmusic:a b".parse().unwrap();
        let foreign: TrackId = "other:dQw4w9WgXcQ".parse().unwrap();
        for track in [bad_track, foreign] {
            assert!(matches!(
                provider
                    .playlist_add(&playlist, std::slice::from_ref(&track))
                    .await,
                Err(ProviderError::NotFound(_))
            ));
            assert!(matches!(
                provider.rate(&track, LikeStatus::Liked).await,
                Err(ProviderError::NotFound(_))
            ));
        }
        let bad_playlist: PlaylistId = "ytmusic:PL../x".parse().unwrap();
        let good: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        assert!(matches!(
            provider.playlist_remove(&bad_playlist, &[good]).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    /// A provider over a stub the test can look into.
    fn watched_provider() -> (YtMusicProvider, Arc<StubCatalog>) {
        let stub = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), stub.clone());
        (provider, stub)
    }

    fn playlist_titles(items: Vec<Item>) -> Vec<String> {
        items
            .into_iter()
            .filter_map(|item| match item {
                Item::Playlist(playlist) => Some(playlist.title),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_playlist_made_renamed_or_deleted_shows_before_the_service_catches_up() {
        let (provider, stub) = watched_provider();
        provider.sign_in(good_cookies()).await.unwrap();
        let track: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();

        // The stub's library never lists what was made, and goes on
        // listing what was deleted, as the service does for a while.
        let made = provider
            .playlist_create(&NewPlaylist {
                title: "  Evening  ".into(),
                description: " Slow ones. ".into(),
                tracks: vec![track],
                ..NewPlaylist::default()
            })
            .await
            .unwrap();
        assert_eq!(made.id.to_string(), "ytmusic:PLmade1");
        assert_eq!(made.title, "Evening");
        assert_eq!(made.owner.as_deref(), Some("Nadia"));
        assert_eq!(made.track_count, Some(1));
        assert!(made.editable);
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert_eq!(playlist_titles(library), ["Evening", "Mine"]);

        provider
            .playlist_edit(&made.id, Some(" Late evening "), Some(""))
            .await
            .unwrap();
        assert_eq!(
            stub.state().edits,
            [(
                "PLmade1".to_owned(),
                Some("Late evening".to_owned()),
                Some(String::new())
            )]
        );
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert_eq!(playlist_titles(library), ["Late evening", "Mine"]);
        // Its own page, which the stub still gives under the old title.
        assert_eq!(
            provider.playlist(&made.id).await.unwrap().0.title,
            "Late evening"
        );

        // One that was there all along is renamed and deleted the same.
        let own: PlaylistId = format!("ytmusic:{OWN_PLAYLIST}").parse().unwrap();
        provider
            .playlist_edit(&own, Some("Morning"), None)
            .await
            .unwrap();
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert_eq!(playlist_titles(library), ["Late evening", "Morning"]);
        assert_eq!(provider.playlist(&own).await.unwrap().0.title, "Morning");
        provider.playlist_delete(&own).await.unwrap();
        provider.playlist_delete(&made.id).await.unwrap();
        assert_eq!(stub.state().deleted, [OWN_PLAYLIST, "PLmade1"]);
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert!(playlist_titles(library).is_empty());

        // Nothing to change asks nothing.
        let edits = stub.state().edits.len();
        provider.playlist_edit(&own, None, None).await.unwrap();
        assert_eq!(stub.state().edits.len(), edits);

        // Another account's library is not this one's.
        provider.sign_out().await.unwrap();
        provider.sign_in(good_cookies()).await.unwrap();
        let library = provider.library(LibrarySection::Playlists).await.unwrap();
        assert_eq!(playlist_titles(library), ["Mine"]);
    }

    #[tokio::test]
    async fn a_playlist_the_service_would_not_take_is_never_asked_for() {
        let (provider, stub) = watched_provider();
        provider.sign_in(good_cookies()).await.unwrap();
        let good: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        let new = |title: &str, description: &str, tracks: Vec<TrackId>| NewPlaylist {
            title: title.into(),
            description: description.into(),
            tracks,
            ..NewPlaylist::default()
        };
        let too_long = "a".repeat(playlists::TITLE_MAX + 1);
        for refused in [
            new("  ", "", Vec::new()),
            new(&too_long, "", Vec::new()),
            new("<b>", "", Vec::new()),
            new(
                "Fine",
                &"a".repeat(playlists::DESCRIPTION_MAX + 1),
                Vec::new(),
            ),
            new("Fine", "", vec!["ytmusic:a b".parse().unwrap()]),
            new("Fine", "", vec!["other:dQw4w9WgXcQ".parse().unwrap()]),
        ] {
            assert!(provider.playlist_create(&refused).await.is_err());
        }
        assert!(stub.state().made.is_empty());
        // As long as it may be, it is taken.
        let longest = "a".repeat(playlists::TITLE_MAX);
        let made = provider
            .playlist_create(&new(&longest, "", vec![good]))
            .await
            .unwrap();
        assert_eq!(made.title, longest);

        // The lists the service keeps, and ids that could not be real,
        // are neither renamed nor deleted.
        for raw in [
            "LM",
            "SE",
            "RDCLAK5uy_mix",
            "OLAK5uy_album",
            "PL../x",
            "PL x",
        ] {
            let id: PlaylistId = format!("ytmusic:{raw}").parse().unwrap();
            assert!(provider.playlist_delete(&id).await.is_err(), "{raw}");
            assert!(
                provider
                    .playlist_edit(&id, Some("Mine now"), None)
                    .await
                    .is_err(),
                "{raw}"
            );
        }
        let foreign: PlaylistId = "other:PLown".parse().unwrap();
        assert!(provider.playlist_delete(&foreign).await.is_err());
        let own: PlaylistId = format!("ytmusic:{OWN_PLAYLIST}").parse().unwrap();
        assert!(
            provider
                .playlist_edit(&own, Some(&too_long), None)
                .await
                .is_err()
        );
        assert!(provider.playlist_edit(&own, Some(" "), None).await.is_err());
        assert!(
            provider
                .playlist_edit(&own, None, Some("<p>"))
                .await
                .is_err()
        );
        assert!(stub.state().deleted.is_empty());
        assert!(stub.state().edits.is_empty());

        // The liked songs are not a playlist to edit, whatever their page
        // looks like.
        let liked: PlaylistId = "ytmusic:LM".parse().unwrap();
        assert!(!provider.playlist(&liked).await.unwrap().0.editable);
    }

    #[tokio::test]
    async fn a_rating_made_here_shows_on_the_liked_songs_opened_as_a_playlist() {
        let (provider, _stub) = watched_provider();
        provider.sign_in(good_cookies()).await.unwrap();
        // The stub's pages go on listing the song whatever is done to it,
        // and say nothing of a like.
        let song: TrackId = "ytmusic:abcdefghijk".parse().unwrap();
        let liked: PlaylistId = "ytmusic:LM".parse().unwrap();
        let other: PlaylistId = "ytmusic:PLother".parse().unwrap();
        let (page, tracks) = provider.playlist(&liked).await.unwrap();
        assert_eq!(page.track_count, Some(1));
        assert_eq!(tracks[0].like, LikeStatus::Liked);

        provider.rate(&song, LikeStatus::Liked).await.unwrap();
        let (_, tracks) = provider.playlist(&other).await.unwrap();
        assert_eq!(tracks[0].like, LikeStatus::Liked);

        provider.rate(&song, LikeStatus::Indifferent).await.unwrap();
        let (page, tracks) = provider.playlist(&liked).await.unwrap();
        assert_eq!(tracks, [], "the like was taken back");
        assert_eq!(page.track_count, Some(0));
        // Another playlist still has the song.
        let (page, tracks) = provider.playlist(&other).await.unwrap();
        assert_eq!(tracks[0].like, LikeStatus::Indifferent);
        assert_eq!(page.track_count, Some(1));
    }

    /// A link to a song is opened by asking for the song and then for its
    /// radio, and one reply holds both.
    #[tokio::test]
    async fn a_song_and_the_radio_after_it_are_one_request() {
        let (provider, stub) = watched_provider();
        let song: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        let other: TrackId = "ytmusic:zyxwvutsrqp".parse().unwrap();
        provider.track(&song).await.unwrap();
        let radio = provider.radio(&song).await.unwrap();
        assert_eq!(stub.state().queues, ["dQw4w9WgXcQ"]);

        // The next radio is a new one, though it is told alike.
        assert_eq!(provider.radio(&song).await.unwrap(), radio);
        assert_eq!(stub.state().queues.len(), 2);

        // Another song's is not taken for it, nor another account's.
        provider.track(&song).await.unwrap();
        provider.radio(&other).await.unwrap();
        assert_eq!(stub.state().queues.len(), 4);
        provider.track(&song).await.unwrap();
        provider.sign_in(good_cookies()).await.unwrap();
        provider.radio(&song).await.unwrap();
        assert_eq!(stub.state().queues.len(), 6);
    }

    #[tokio::test]
    async fn a_play_is_reported_only_for_an_account_and_a_real_id() {
        let (provider, stub) = watched_provider();
        assert!(provider.capabilities().has(Capability::PlayReporting));
        let track: TrackId = "ytmusic:dQw4w9WgXcQ".parse().unwrap();
        assert!(matches!(
            provider.report_played(&track).await,
            Err(ProviderError::AuthRequired)
        ));
        provider.sign_in(good_cookies()).await.unwrap();
        provider.report_played(&track).await.unwrap();
        for bad in ["ytmusic:a b", "other:dQw4w9WgXcQ", "ytmusic:x&list=y"] {
            let bad: TrackId = bad.parse().unwrap();
            assert!(matches!(
                provider.report_played(&bad).await,
                Err(ProviderError::NotFound(_))
            ));
        }
        assert_eq!(stub.state().played, ["dQw4w9WgXcQ"]);
        provider.sign_out().await.unwrap();
        assert!(provider.report_played(&track).await.is_err());
        assert_eq!(stub.state().played.len(), 1);
    }

    #[tokio::test]
    async fn a_dislike_is_remembered_over_a_list_that_has_not_caught_up() {
        let (provider, _stub) = watched_provider();
        provider.sign_in(good_cookies()).await.unwrap();
        let track: TrackId = "ytmusic:abcdefghijk".parse().unwrap();
        // The stub lists this song among the songs with no rating at all,
        // whatever was done to it.
        provider.rate(&track, LikeStatus::Disliked).await.unwrap();
        let songs = provider.library(LibrarySection::Tracks).await.unwrap();
        assert!(matches!(
            &songs[0],
            Item::Track(song) if song.like == LikeStatus::Disliked
        ));
        provider.rate(&track, LikeStatus::Liked).await.unwrap();
        let songs = provider.library(LibrarySection::Tracks).await.unwrap();
        assert!(matches!(
            &songs[0],
            Item::Track(song) if song.like == LikeStatus::Liked
        ));
    }

    #[tokio::test]
    async fn search_returns_one_shelf_of_songs() {
        let provider = offline_provider();
        let results = provider
            .search(&SearchQuery::new(" lantern "))
            .await
            .unwrap();
        let titles: Vec<_> = results.tracks().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Paper Lanterns"]);
        assert_eq!(results.shelves.len(), 1);
    }

    #[tokio::test]
    async fn an_empty_search_asks_nothing_and_finds_nothing() {
        let provider = offline_provider();
        let results = provider.search(&SearchQuery::new("   ")).await.unwrap();
        assert_eq!(results.tracks().count(), 0);
    }

    #[tokio::test]
    async fn a_partly_typed_search_is_completed_and_nothing_typed_asks_nothing() {
        let provider = offline_provider();
        // As it was typed, the space at its end included.
        let found = provider.search_suggestions("lantern ").await.unwrap();
        let queries: Vec<&str> = found.iter().map(|s| s.query.as_str()).collect();
        assert_eq!(queries, ["lantern s", "lantern  live"]);
        assert!(found[0].parts[0].typed);

        // The stub fails if it is asked.
        for nothing in ["", "  "] {
            assert_eq!(provider.search_suggestions(nothing).await.unwrap(), []);
        }
    }

    #[tokio::test]
    async fn a_search_without_a_filter_mixes_kinds_and_a_filter_narrows_it() {
        let provider = offline_provider();
        let everything = provider.search(&SearchQuery::new("lantern")).await.unwrap();
        assert!(matches!(everything.top, Some(Item::Artist(_))));
        assert_eq!(everything.shelves[0].items.len(), 2);

        let albums = SearchQuery {
            text: "lantern".into(),
            filter: Some(SearchFilter::Albums),
        };
        let albums = provider.search(&albums).await.unwrap();
        assert_eq!(albums.top, None);
        assert!(matches!(albums.shelves[0].items[..], [Item::Album(_)]));

        // Songs alone still come as one shelf of tracks.
        let songs = SearchQuery {
            text: "lantern".into(),
            filter: Some(SearchFilter::Tracks),
        };
        assert_eq!(provider.search(&songs).await.unwrap().tracks().count(), 1);
    }

    #[tokio::test]
    async fn pages_are_only_asked_for_with_ids_that_could_be_real() {
        let provider = offline_provider();
        let album: AlbumId = "ytmusic:MPREb_album".parse().expect("valid id");
        let (found, tracks) = provider.album(&album).await.unwrap();
        assert_eq!((found.title.as_str(), tracks.len()), ("Lanterns", 1));

        let artist: ArtistId = "ytmusic:UCartist".parse().expect("valid id");
        assert_eq!(provider.artist(&artist).await.unwrap().0.name, "Nadia Rowe");
        let playlist: PlaylistId = "ytmusic:PLlist".parse().expect("valid id");
        assert_eq!(provider.playlist(&playlist).await.unwrap().1.len(), 1);

        // Not an album's id; another provider's id; characters no id has.
        for refused in [
            "ytmusic:UCartist",
            "other:MPREb_album",
            "ytmusic:MPREb_../x",
        ] {
            let id: AlbumId = refused.parse().expect("valid id");
            assert!(
                matches!(provider.album(&id).await, Err(ProviderError::NotFound(_))),
                "{refused}"
            );
        }
        let odd: PlaylistId = "ytmusic:PL list?x=1".parse().expect("valid id");
        assert!(matches!(
            provider.playlist(&odd).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn comments_are_asked_for_with_the_songs_own_token_and_then_with_the_one_given() {
        let catalog = Arc::new(StubCatalog::default());
        let provider = YtMusicProvider::with_catalog(Arc::new(StubResolver), catalog.clone());
        let song: TrackId = "ytmusic:madeupSng01".parse().unwrap();

        let first = provider.comments(&song, None).await.unwrap();
        assert_eq!(first.comments.len(), 2);
        let more = first.more.as_deref().unwrap();
        let next = provider.comments(&song, Some(more)).await.unwrap();
        assert_eq!(next.more, None);
        assert_eq!(
            catalog.state().tokens,
            [
                "Eg0SC21hZGV1cFNuZzAxGAYyJyIRIgttYWRldXBTbmcwMTAAeAIwAEIQY29tbWVudHMtc2VjdGlvbg==",
                "next"
            ]
        );

        // Nothing is asked with an id that could not be a song's, or with
        // a token that could not be the service's.
        for raw in ["--exec=rm", "has space", "x"] {
            let id = TrackId::new(provider.id().clone(), raw).unwrap();
            assert!(
                matches!(
                    provider.comments(&id, None).await,
                    Err(ProviderError::NotFound(_))
                ),
                "{raw}"
            );
        }
        for token in ["", "\"}, \"x\": {", "two words"] {
            assert!(
                matches!(
                    provider.comments(&song, Some(token)).await,
                    Err(ProviderError::Other(_))
                ),
                "{token:?}"
            );
        }
        assert_eq!(catalog.state().tokens.len(), 2, "nothing more was asked");
    }

    #[tokio::test]
    async fn a_podcast_is_only_asked_for_with_an_id_that_could_be_one() {
        let provider = offline_provider();
        let show: PodcastId = "ytmusic:MPSPPLshow".parse().unwrap();
        let (podcast, episodes) = provider.podcast(&show).await.unwrap();
        assert_eq!(podcast.id, show);
        assert_eq!(episodes.len(), 1);
        // An album's page, a bare prefix, another provider's show and an
        // id that is no id.
        for raw in [
            "ytmusic:MPREb_album",
            "ytmusic:MPSP",
            "other:MPSPPLshow",
            "ytmusic:MPSP/../x",
        ] {
            let id: PodcastId = raw.parse().unwrap();
            assert!(
                matches!(provider.podcast(&id).await, Err(ProviderError::NotFound(_))),
                "{raw}"
            );
        }

        // Both searches reach the catalogue with their filter.
        for (filter, title) in [
            (SearchFilter::Podcasts, "Podcasts"),
            (SearchFilter::Episodes, "Episodes"),
        ] {
            let found = provider
                .search(&SearchQuery {
                    text: "signal".into(),
                    filter: Some(filter),
                })
                .await
                .unwrap();
            assert_eq!(found.shelves[0].title, title);
        }
    }

    #[tokio::test]
    async fn radio_follows_the_seed_without_repeating_anything() {
        let provider = offline_provider();
        let seed: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        let titles: Vec<_> = provider
            .radio(&seed)
            .await
            .unwrap()
            .into_iter()
            .map(|track| track.title)
            .collect();
        assert_eq!(titles, ["Low Tide", "High Tide"]);
    }

    #[tokio::test]
    async fn looks_one_track_up() {
        let provider = offline_provider();
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        assert_eq!(provider.track(&id).await.unwrap().title, "The seed");

        // The service answered, but not about this track.
        let unknown: TrackId = "ytmusic:unknownVideo".parse().expect("valid id");
        assert!(matches!(
            provider.track(&unknown).await,
            Err(ProviderError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn lyrics_are_asked_for_only_with_ids_that_could_be_real() {
        let provider = offline_provider();
        assert!(provider.capabilities().has(Capability::Lyrics));
        let with: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        let lyrics = provider.lyrics(&with).await.unwrap().expect("it has some");
        assert_eq!(lyrics.source, "Source: A stub");
        let without: TrackId = "ytmusic:abcdefghijk".parse().expect("valid id");
        assert_eq!(provider.lyrics(&without).await.unwrap(), None);

        let odd = TrackId::new(provider.id().clone(), "../../etc").expect("non-empty");
        let foreign: TrackId = "someone-else:dQw4w9WgXcQ".parse().expect("valid id");
        for id in [odd, foreign] {
            assert!(
                matches!(provider.lyrics(&id).await, Err(ProviderError::NotFound(_))),
                "{id} must be refused"
            );
        }
    }

    #[tokio::test]
    async fn refuses_ids_that_are_not_video_ids() {
        let provider = offline_provider();
        for raw in ["--exec=rm", "a b", "x", "../../etc/passwd"] {
            let id = TrackId::new(provider.id().clone(), raw).expect("non-empty");
            assert!(
                matches!(
                    provider.playback(&id, &ResolveOptions::default()).await,
                    Err(ProviderError::NotFound(_))
                ),
                "{raw} must be refused"
            );
            assert!(
                matches!(provider.radio(&id).await, Err(ProviderError::NotFound(_))),
                "{raw} must be refused as a radio seed"
            );
            assert!(
                matches!(provider.track(&id).await, Err(ProviderError::NotFound(_))),
                "{raw} must be refused as a track to look up"
            );
        }
    }

    #[test]
    fn works_out_what_a_web_address_points_at() {
        let provider = offline_provider();
        let target = |url: &str| provider.link_target(url);
        let shown = |target: Option<LinkTarget>| match target {
            Some(LinkTarget::Track(id)) => format!("track {id}"),
            Some(LinkTarget::Album(id)) => format!("album {id}"),
            Some(LinkTarget::Artist(id)) => format!("artist {id}"),
            Some(LinkTarget::Playlist(id)) => format!("playlist {id}"),
            Some(LinkTarget::Podcast(id)) => format!("podcast {id}"),
            None => "nothing".to_owned(),
        };
        for (url, expected) in [
            (
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
                "track ytmusic:dQw4w9WgXcQ",
            ),
            // A track that was playing from a playlist is still a track.
            (
                "https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ",
                "track ytmusic:dQw4w9WgXcQ",
            ),
            (
                "https://music.youtube.com/playlist?list=PL0123456789abcdef",
                "playlist ytmusic:PL0123456789abcdef",
            ),
            (
                "https://music.youtube.com/channel/UC4JNeITH4P7G51C1hJoG6vQ",
                "artist ytmusic:UC4JNeITH4P7G51C1hJoG6vQ",
            ),
            (
                "https://music.youtube.com/browse/MPREb_bSAQXEE4uF4",
                "album ytmusic:MPREb_bSAQXEE4uF4",
            ),
            (
                "https://music.youtube.com/browse/MPSPPLmadeupShow1",
                "podcast ytmusic:MPSPPLmadeupShow1",
            ),
            // An episode's page plays the episode.
            (
                "https://music.youtube.com/browse/MPEDmadeupEp001",
                "track ytmusic:madeupEp001",
            ),
            ("https://music.youtube.com/browse/MPSP", "nothing"),
            ("https://music.youtube.com/browse/MPED--exec=rm", "nothing"),
            ("https://music.youtube.com/watch?v=--exec=rm", "nothing"),
            ("https://music.youtube.com/watch", "nothing"),
            ("https://music.youtube.com/explore", "nothing"),
            ("https://music.youtube.com/browse/FEmusic_home", "nothing"),
            ("http://music.youtube.com/watch?v=dQw4w9WgXcQ", "nothing"),
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "nothing"),
            (
                "https://music.youtube.com.example.net/watch?v=dQw4w9WgXcQ",
                "nothing",
            ),
            ("not an address", "nothing"),
        ] {
            assert_eq!(shown(target(url)), expected, "{url}");
        }
    }

    #[test]
    fn builds_the_watch_url() {
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        assert_eq!(
            watch_url(&id),
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }
}
