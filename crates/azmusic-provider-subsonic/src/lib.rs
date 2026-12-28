// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Subsonic provider: the music library of a server the user runs, or
//! has an account on, that speaks the Subsonic API. Navidrome, Gonic,
//! Airsonic-Advanced and Ampache do, among others, and some of them the
//! OpenSubsonic additions to it, which are used where a server has them.
//!
//! - Signing in takes the server's address, a user name and a password
//!   (`address` has the rule for what counts as an address).
//! - **What is kept.** The API has no session a server hands out. Every
//!   request names the user and carries a salt with the MD5 of the
//!   password and that salt. One such pair is made at sign-in, from a
//!   long random salt, and the address, the user name and the pair are
//!   what is kept in the [`SecretStore`]; the password is never sent and
//!   is forgotten. The pair lets whoever holds it use that server as the
//!   user, exactly as a session key would, and unlike one it cannot be
//!   taken back: it holds until the password is changed. It does not give
//!   the password away, though a weak password can be found from it by
//!   trying, MD5 being quick.
//! - A server that takes only the password itself with every request is
//!   refused in words. That is one from before API version 1.13, and
//!   Nextcloud Music.
//! - **The sign-in is in every address** (`api`), the audio's included,
//!   which the audio engine has to be given. A cover's address would
//!   travel further than that, so covers are fetched here and handed out
//!   as files (`covers`).
//! - A song is saved as the file the server has (`save`), with a copy of
//!   the cover fetched here.
//! - A star is a like. There is no dislike: one only takes the star back.
//! - Lists are read a page at a time where the API has pages, and up to a
//!   limit, since a server can hold any amount of music.
//!
//! It was written on 2026-12-24 from the published descriptions of the
//! Subsonic API (1.16.1) and of OpenSubsonic, and from Navidrome's notes on
//! its own side of them. On 2026-12-26 it met real servers, each in a
//! container with a small made-up library: Navidrome 0.66.0, Gonic 0.23.0,
//! Koel 10.0.0, Ampache 8.5.0 and Funkwhale 2.0.18. What was found is in
//! `docs/src/user/subsonic-servers.md`, and `tests/real_server.rs` is how
//! to do it again. The other tests meet a stand-in.
//!
//! azmusic is not affiliated with or endorsed by Subsonic or any of these
//! projects.

mod address;
mod api;
mod covers;
mod items;
mod save;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, LikeStatus, Lyrics, Page, Playlist, PlaylistId,
    ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Account, AudioQuality, AuthState, Capabilities, Capability, Credentials, LibrarySection,
    NewPlaylist, Playback, PlaylistPrivacy, Provider, ProviderError, ResolveOptions, Result,
    SaveTarget, SavedFile, SecretStore, SignInMethod, SourceKind, StreamDescriptor,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use api::{Answer, Http, Session};
use covers::Covers;
use items::{Kind, Pictures, Reader, Row};
use save::{Limits, Workplace};

/// The provider id that prefixes every Subsonic item id, and the name the
/// sign-in is kept under.
pub const PROVIDER_ID: &str = "subsonic";

/// How many items are asked for at a time: the most the API gives.
const PAGE: usize = 500;

/// The most of one part of the library that is read. Albums come newest
/// first; what is cut off of the rest is whatever the server puts last.
const MOST_OF_LIBRARY: usize = 2_000;

/// How many ids go into one address when a playlist is changed. An id is
/// some 32 characters and servers refuse an address of some eight
/// thousand.
const IDS_AT_A_TIME: usize = 100;

/// How long a shelf is on the home page and an artist's page.
const SHELF: usize = 20;

/// How many results of one kind a search for that kind alone gives.
const MANY: usize = 200;

/// How many tracks follow a track as its radio.
const RADIO: &str = "50";

/// What a small stream is limited to, in kbit/s.
const SMALL: u64 = 128;

/// The OpenSubsonic extension that brings lyrics by a song's id.
const SONG_LYRICS: &str = "songLyrics";

/// The API's number for something that is not there.
const NOT_FOUND: u64 = 70;

/// What is kept in the [`SecretStore`], as JSON. The crate's own words say
/// what the salt and the token are worth.
#[derive(Serialize, Deserialize)]
struct Kept {
    address: String,
    username: String,
    salt: String,
    token: String,
}

/// Where the provider stands with the server.
#[derive(Clone, Default)]
enum Standing {
    /// What an earlier run kept has not been looked at yet.
    #[default]
    Unread,
    SignedOut,
    SignedIn {
        session: Arc<Session>,
        /// Whether the server has said in this run that the sign-in holds.
        confirmed: bool,
    },
    /// The server no longer takes the sign-in.
    Expired,
}

impl Standing {
    fn auth_state(&self) -> AuthState {
        match self {
            Self::Unread | Self::SignedOut => AuthState::SignedOut,
            Self::SignedIn { session, .. } => AuthState::SignedIn(account(session)),
            Self::Expired => AuthState::Expired,
        }
    }
}

/// The Subsonic provider. See the crate's own words for what it does.
pub struct SubsonicProvider {
    id: ProviderId,
    http: Http,
    secrets: Arc<dyn SecretStore>,
    covers: Covers,
    standing: Mutex<Standing>,
    /// Held through a sign-in or a sign-out, so that two do not mix.
    changing: Mutex<()>,
    /// What a server is held to while a song is saved.
    limits: Limits,
}

impl std::fmt::Debug for SubsonicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubsonicProvider").finish_non_exhaustive()
    }
}

impl SubsonicProvider {
    /// A provider that keeps its sign-in in `secrets`, and looks there for
    /// one from an earlier run the first time it is asked for anything.
    /// Covers are kept in `cache_dir`, which is made when there is one to
    /// keep; without it nothing has a cover. Fails only when the system's
    /// encryption library cannot be used.
    pub fn new(secrets: Arc<dyn SecretStore>, cache_dir: Option<PathBuf>) -> Result<Self> {
        Ok(Self {
            id: ProviderId::new(PROVIDER_ID)
                .map_err(|error| ProviderError::Other(error.to_string()))?,
            http: Http::new()?,
            secrets,
            covers: Covers::new(cache_dir),
            standing: Mutex::default(),
            changing: Mutex::default(),
            limits: Limits::default(),
        })
    }

    /// Where the provider stands, with what an earlier run kept taken up.
    async fn standing(&self) -> tokio::sync::MutexGuard<'_, Standing> {
        let mut standing = self.standing.lock().await;
        if matches!(*standing, Standing::Unread) {
            let kept = match self.secrets.load(PROVIDER_ID).await {
                Ok(kept) => kept.and_then(|text| serde_json::from_str::<Kept>(&text).ok()),
                Err(error) => {
                    tracing::warn!(%error, "could not look for a saved Subsonic sign-in");
                    None
                }
            };
            *standing = kept
                .and_then(|kept| {
                    let base = Url::parse(&kept.address).ok()?;
                    let session = Session::new(base, kept.username, kept.salt, kept.token);
                    Some(Standing::SignedIn {
                        session: Arc::new(session),
                        confirmed: false,
                    })
                })
                .unwrap_or(Standing::SignedOut);
        }
        standing
    }

    /// Who is signed in, for a request that cannot be made as nobody.
    async fn session(&self) -> Result<Arc<Session>> {
        match &*self.standing().await {
            Standing::SignedIn { session, .. } => Ok(session.clone()),
            Standing::Expired => Err(ProviderError::AuthExpired),
            Standing::Unread | Standing::SignedOut => Err(ProviderError::AuthRequired),
        }
    }

    /// Changes where the provider stands, unless `session` has been
    /// replaced since the question that led here was asked. Gives where it
    /// stands after that.
    async fn settle(&self, session: &Arc<Session>, to: Standing) -> Standing {
        let mut standing = self.standing().await;
        if matches!(&*standing, Standing::SignedIn { session: now, .. } if Arc::ptr_eq(now, session))
        {
            *standing = to;
        }
        standing.clone()
    }

    /// Asks an endpoint as `session` and gives the answer whatever it is,
    /// except for one about who is asking, which means the same
    /// everywhere.
    async fn send(
        &self,
        session: &Arc<Session>,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<Answer> {
        let answer = self.http.ask(session, endpoint, query).await?;
        self.look_at(session, endpoint, answer).await
    }

    /// Fails for an answer about who is asking and gives back any other.
    ///
    /// The answer may come after the user has signed in afresh or out, and
    /// then says nothing about that: the error is not
    /// [`ProviderError::AuthExpired`] then, which whoever asked takes to be
    /// about the account signed in now.
    async fn look_at(
        &self,
        session: &Arc<Session>,
        endpoint: &str,
        answer: Answer,
    ) -> Result<Answer> {
        match answer {
            Answer::Failed(code) if api::refuses_sign_in(code) => {
                match self.settle(session, Standing::Expired).await {
                    // Also for the second of two requests refused at once.
                    Standing::Expired => {
                        tracing::warn!(code, "the Subsonic server no longer accepts the sign-in");
                        Err(ProviderError::AuthExpired)
                    }
                    _ => {
                        tracing::debug!(
                            code,
                            "the Subsonic server refused a sign-in that is no longer used"
                        );
                        Err(ProviderError::Other(
                            "Your sign-in changed while the Subsonic server was being asked. Try \
                             again."
                                .into(),
                        ))
                    }
                }
            }
            answer => {
                match answer {
                    Answer::Done(_) | Answer::Empty => {}
                    Answer::Failed(code) => {
                        tracing::debug!(endpoint, code, "the Subsonic server refused a request");
                    }
                    Answer::Strange(status) => {
                        let status = status.as_u16();
                        tracing::debug!(endpoint, status, "an answer that is not the API's");
                    }
                }
                Ok(answer)
            }
        }
    }

    /// Asks an endpoint for something it has to give. `what` names it,
    /// should it not be there.
    async fn ask(
        &self,
        session: &Arc<Session>,
        endpoint: &str,
        query: &[(&str, &str)],
        what: &str,
    ) -> Result<Value> {
        match self.send(session, endpoint, query).await? {
            Answer::Done(value) => Ok(value),
            other => Err(failure(&other, what)),
        }
    }

    /// Asks an endpoint for something a page can do without: not every
    /// server has every endpoint, and some fail at the ones that ask a
    /// service on the internet.
    async fn ask_if_there(
        &self,
        session: &Arc<Session>,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<Value>> {
        match self.send(session, endpoint, query).await? {
            Answer::Done(value) => Ok(Some(value)),
            _ => Ok(None),
        }
    }

    /// Whether the server has an OpenSubsonic extension. It is asked for
    /// its list once in a run.
    async fn has_extension(&self, session: &Arc<Session>, name: &str) -> Result<bool> {
        let extensions = session
            .extensions
            .get_or_try_init(|| async {
                let answer = self
                    .ask_if_there(session, "getOpenSubsonicExtensions", &[])
                    .await?;
                Ok::<_, ProviderError>(answer.as_ref().map(api::extensions).unwrap_or_default())
            })
            .await?;
        Ok(extensions.contains(name))
    }

    /// Some of the albums, in one of the orders the server has.
    async fn albums(&self, session: &Arc<Session>, order: &str, most: usize) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        while rows.len() < most {
            let size = PAGE.min(most - rows.len());
            let query = [
                ("type", order),
                ("size", &size.to_string()),
                ("offset", &rows.len().to_string()),
            ];
            let mut answer = self
                .ask(session, "getAlbumList2", &query, "the albums")
                .await?;
            let got = answer
                .get_mut("albumList2")
                .map(|found| Row::listed(Kind::Album, found, "album"))
                .unwrap_or_default();
            let last = got.len() < size;
            rows.extend(got);
            if last {
                break;
            }
        }
        rows.truncate(most);
        Ok(rows)
    }

    /// Every song, by a search for nothing. OpenSubsonic asks servers to
    /// answer that with everything they have; one that finds nothing and
    /// does not claim to be such a server has only not understood.
    async fn songs(&self, session: &Arc<Session>) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        while rows.len() < MOST_OF_LIBRARY {
            let size = PAGE.min(MOST_OF_LIBRARY - rows.len());
            let query = [
                ("query", ""),
                ("artistCount", "0"),
                ("albumCount", "0"),
                ("songCount", &size.to_string()),
                ("songOffset", &rows.len().to_string()),
            ];
            let (got, knows) = match self.send(session, "search3", &query).await? {
                Answer::Done(mut answer) => (
                    answer
                        .get_mut("searchResult3")
                        .map(|found| Row::listed(Kind::Song, found, "song"))
                        .unwrap_or_default(),
                    items::flag(&answer, "openSubsonic") == Some(true),
                ),
                other if rows.is_empty() => {
                    tracing::debug!("the Subsonic server does not take an empty search");
                    match other {
                        // A refusal of what was asked, not of who asked.
                        Answer::Failed(50 | 60) => return Err(failure(&other, "the songs")),
                        _ => (Vec::new(), false),
                    }
                }
                other => return Err(failure(&other, "the songs")),
            };
            if got.is_empty() && rows.is_empty() && !knows {
                return Err(ProviderError::Other(
                    "This server cannot list all of its songs. Look under the albums, or search."
                        .into(),
                ));
            }
            let last = got.len() < size;
            rows.extend(got);
            if last {
                break;
            }
        }
        rows.truncate(MOST_OF_LIBRARY);
        Ok(rows)
    }

    async fn playlists(&self, session: &Arc<Session>) -> Result<Vec<Row>> {
        let mut answer = self
            .ask(session, "getPlaylists", &[], "the playlists")
            .await?;
        Ok(answer
            .get_mut("playlists")
            .map(|found| Row::listed(Kind::Playlist, found, "playlist"))
            .unwrap_or_default())
    }

    async fn song(&self, session: &Arc<Session>, raw: &str, what: &str) -> Result<Row> {
        self.one(session, "getSong", raw, Kind::Song, "song", what)
            .await
    }

    /// The one thing an endpoint gives for an id.
    async fn one(
        &self,
        session: &Arc<Session>,
        endpoint: &str,
        raw: &str,
        kind: Kind,
        name: &str,
        what: &str,
    ) -> Result<Row> {
        let mut answer = self.ask(session, endpoint, &[("id", raw)], what).await?;
        answer
            .get_mut(name)
            .map(|found| Row::new(kind, found.take()))
            // Some servers give the nearest thing, or an empty one.
            .filter(|row| row.id().as_deref() == Some(raw))
            .ok_or_else(|| ProviderError::NotFound(what.to_owned()))
    }

    /// Fetches the covers of everything that goes on one page.
    async fn pictures<'a>(
        &self,
        session: &Arc<Session>,
        rows: impl IntoIterator<Item = &'a Row>,
    ) -> Pictures {
        let (pictures, wanted) = Pictures::wanted(rows);
        pictures.at(self.covers.at_hand(&self.http, session, wanted).await)
    }

    fn reader<'a>(&'a self, session: &'a Session, pictures: &'a Pictures) -> Reader<'a> {
        Reader {
            provider: &self.id,
            user: &session.user,
            pictures,
            is_ampache: session.is_ampache() == Some(true),
        }
    }

    /// Shelves for a page, the empty ones left out.
    async fn shelves(&self, session: &Arc<Session>, shelves: Vec<(&str, Vec<Row>)>) -> Vec<Shelf> {
        let pictures = self
            .pictures(session, shelves.iter().flat_map(|(_, rows)| rows))
            .await;
        let reader = self.reader(session, &pictures);
        shelves
            .into_iter()
            .map(|(title, rows)| Shelf {
                title: title.to_owned(),
                items: reader.items(&rows),
            })
            .filter(|shelf| !shelf.items.is_empty())
            .collect()
    }

    /// The server's own id for an item, if it is this provider's and
    /// could be one.
    fn raw<'a>(&self, provider: &ProviderId, raw: &'a str) -> Result<&'a str> {
        if provider == &self.id && items::is_item_id(raw) {
            Ok(raw)
        } else {
            Err(ProviderError::NotFound(format!("{provider}:{raw}")))
        }
    }

    fn raws<'a>(&self, tracks: &'a [TrackId]) -> Result<Vec<&'a str>> {
        tracks
            .iter()
            .map(|track| self.raw(track.provider(), track.raw()))
            .collect()
    }

    /// Adds songs to the end of a playlist, as many at a time as fit.
    async fn add_songs(
        &self,
        session: &Arc<Session>,
        playlist: &str,
        songs: &[&str],
        what: &str,
    ) -> Result<()> {
        for some in songs.chunks(IDS_AT_A_TIME) {
            let changes = some.iter().map(|song| ("songIdToAdd", *song)).collect();
            self.update_playlist(session, playlist, changes, what)
                .await?;
        }
        Ok(())
    }

    /// Changes a playlist, in as many ways as `changes` has.
    ///
    /// An Ampache (8.5.0) makes a playlist private with every change that
    /// does not say it is to be public, and does not hear a value that is
    /// `0`, which is the first place on a playlist. So it is told what the
    /// playlist was, and that place is written `00`.
    async fn update_playlist<'a>(
        &self,
        session: &Arc<Session>,
        playlist: &'a str,
        mut changes: Vec<(&'a str, &'a str)>,
        what: &str,
    ) -> Result<()> {
        if session.is_ampache().is_none() {
            // Nothing has been asked in this run yet that would tell.
            self.ask(session, api::PING, &[], what).await?;
        }
        if session.is_ampache() == Some(true) {
            for (name, value) in &mut changes {
                if *name == "songIndexToRemove" && *value == "0" {
                    *value = "00";
                }
            }
            if !changes.iter().any(|(name, _)| *name == "public") {
                let list = self
                    .one(
                        session,
                        "getPlaylist",
                        playlist,
                        Kind::Playlist,
                        "playlist",
                        what,
                    )
                    .await?;
                if items::flag(&list.value, "public") == Some(true) {
                    changes.push(("public", "true"));
                }
            }
        }
        changes.insert(0, ("playlistId", playlist));
        self.ask(session, "updatePlaylist", &changes, what).await?;
        Ok(())
    }
}

/// What an answer that is not the one wanted comes to. The server's own
/// words are left out: they can repeat what was asked, sign-in included.
fn failure(answer: &Answer, what: &str) -> ProviderError {
    match answer {
        Answer::Failed(NOT_FOUND) => ProviderError::NotFound(what.to_owned()),
        Answer::Failed(50) => not_allowed(),
        Answer::Failed(60) => {
            ProviderError::Other("The trial period of the Subsonic server is over.".into())
        }
        Answer::Failed(0) => ProviderError::Other(
            "The Subsonic server could not do that. Its log may say why.".into(),
        ),
        Answer::Failed(code) => {
            ProviderError::Incompatible(format!("the Subsonic server answered with error {code}"))
        }
        Answer::Strange(status) => match status.as_u16() {
            401 | 403 => not_allowed(),
            404 | 410 | 501 => {
                ProviderError::Other("This Subsonic server does not have that.".into())
            }
            code => {
                ProviderError::Incompatible(format!("the Subsonic server answered with {code}"))
            }
        },
        Answer::Done(_) | Answer::Empty => {
            ProviderError::Incompatible("the reply could not be read".into())
        }
    }
}

fn not_allowed() -> ProviderError {
    ProviderError::Other("The Subsonic server does not let this account do that.".into())
}

/// A title as it is sent: trimmed, and not empty.
fn title_of(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() {
        Err(ProviderError::Other("A playlist needs a title.".into()))
    } else {
        Ok(title)
    }
}

/// The API tells nothing about an account but its name.
fn account(session: &Session) -> Account {
    Account {
        name: session.user.clone(),
        avatar_url: None,
        premium: None,
    }
}

#[async_trait]
impl Provider for SubsonicProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Subsonic"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Server
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::Rating)
            .with(Capability::PlaylistEditing)
            .with(Capability::Lyrics)
            .with(Capability::Radio)
            .with(Capability::PlayReporting)
            .with(Capability::Saving)
    }

    /// Finds the audio.
    ///
    /// The file is asked for as it is (`format=raw`): mpv plays whatever a
    /// library holds, seeking works, and the server has nothing to
    /// convert. Only for the low quality, and only when the file is larger
    /// than that, is the server asked to make it smaller. What it converts
    /// it sends as it goes, so in such a stream one can only seek within
    /// what has arrived.
    ///
    /// **The address has the sign-in in it**, since the API has no other
    /// place for one. It does not run out.
    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        let row = self.song(&session, raw, &track.to_string()).await?;
        let known = self
            .reader(&session, &Pictures::default())
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(track.to_string()))?;
        let bitrate = items::number(&row.value, "bitRate").filter(|bitrate| *bitrate > 0);
        let smaller =
            options.quality == AudioQuality::Low && bitrate.is_none_or(|bitrate| bitrate > SMALL);
        let limit = SMALL.to_string();
        let how = if smaller {
            ("maxBitRate", limit.as_str())
        } else {
            ("format", "raw")
        };
        let url = session.signed("stream", &[("id", raw), how]);
        let own_server = address::own_server(&url);
        let mut stream = StreamDescriptor::from_url(url);
        stream.own_server = Some(own_server);
        stream.duration = known.duration;
        if smaller {
            // What it is converted to is the server's choice.
            stream.bitrate_kbps = u32::try_from(SMALL).ok();
        } else {
            stream.codec = items::text(&row.value, "suffix");
            stream.bitrate_kbps = bitrate.and_then(|bitrate| u32::try_from(bitrate).ok());
        }
        Ok(Playback::Stream(stream))
    }

    /// Saves the file the server has, and the track's cover.
    ///
    /// It is always the original, whatever quality is asked for: there is
    /// nothing better to be had, and a copy to keep is not the place to
    /// lose some of it. The quality a stream is limited to is about the
    /// line it goes over.
    ///
    /// It is asked for through `download` and not `stream`: an API with an
    /// endpoint for this lets whoever runs the server say who may use it,
    /// and a refusal there is not to be got around by way of the other.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<SavedFile> {
        let raw = self.raw(track.id.provider(), track.id.raw())?;
        let session = self.session().await?;
        let what = track.id.to_string();
        let row = self.song(&session, raw, &what).await?;
        if !row.is_music() {
            return Err(ProviderError::NotFound(what));
        }

        let mut incoming = self.http.open(&session, raw, self.limits.stall).await?;
        let begun = incoming.beginning().await?;
        let kind = incoming.kind();
        // A part of the file, which nobody asked for, will not do either.
        if incoming.status() != StatusCode::OK || save::is_document(&kind, &begun) {
            let answer = incoming.answer(begun).await?;
            let answer = self.look_at(&session, api::DOWNLOAD, answer).await?;
            return Err(match answer {
                Answer::Done(_) | Answer::Empty | Answer::Strange(StatusCode::OK) => {
                    ProviderError::Incompatible(
                        "the Subsonic server sent something other than the song".into(),
                    )
                }
                other => failure(&other, &what),
            });
        }
        let suffix = items::text(&row.value, "suffix");
        let converted = save::converted_to(suffix.as_deref(), &kind, &begun);
        let audio = save::place(target, converted.or(suffix.as_deref()), &kind)?;
        let workplace = Workplace::new(target)?;
        workplace
            .take_in(&mut incoming, begun, self.limits.most)
            .await?;
        let (_, wanted) = Pictures::wanted([&row]);
        let cover = match wanted.into_iter().next() {
            Some(id) => self.covers.to_save(&self.http, &session, id).await,
            None => None,
        };
        let mut saved = workplace.finish(target, audio, cover).await?;
        saved.note = converted.map(|_| save::CONVERTED.to_owned());
        Ok(saved)
    }

    /// Answers from what is kept, and asks the server once in a run
    /// whether that still holds. A server that cannot be reached has not
    /// said otherwise, so the user stays signed in and it is asked again
    /// the next time. If the user signs in or out while it is asked, the
    /// answer is about that and not about what was kept.
    async fn auth_state(&self) -> AuthState {
        let standing = self.standing().await.clone();
        let Standing::SignedIn {
            session,
            confirmed: false,
        } = standing
        else {
            return standing.auth_state();
        };
        match self.send(&session, api::PING, &[]).await {
            Ok(Answer::Done(_)) => {
                let confirmed = Standing::SignedIn {
                    session: session.clone(),
                    confirmed: true,
                };
                self.settle(&session, confirmed).await;
            }
            Ok(_) => tracing::warn!("the Subsonic server did not check the saved sign-in"),
            // Noted already.
            Err(ProviderError::AuthExpired) => {}
            Err(error) => {
                tracing::warn!(%error, "could not check the saved Subsonic sign-in yet");
            }
        }
        self.standing().await.auth_state()
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let Credentials::Server {
            address,
            username,
            password,
        } = credentials
        else {
            return Err(ProviderError::Other(
                "A Subsonic server is signed in to with its address, a user name and a password."
                    .into(),
            ));
        };
        let username = username.trim();
        if username.is_empty() {
            return Err(ProviderError::Other(
                "Type your user name on the Subsonic server.".into(),
            ));
        }
        let _changing = self.changing.lock().await;
        let base = self.http.find_server(&address).await?;
        let salt = api::new_salt()?;
        let token = api::token(&password, &salt)?;
        // It is not needed again, whatever the answer.
        drop(password);
        let session = Session::new(base, username.to_owned(), salt, token);
        match self.http.ask(&session, api::PING, &[]).await? {
            Answer::Done(_) => {}
            Answer::Failed(40) => {
                return Err(ProviderError::Other(
                    // As Ampache, Funkwhale and Koel have.
                    "The Subsonic server does not take this user name and password. Some servers \
                     have a separate password or key for apps like this one: look for it in your \
                     account's settings on the server and type that."
                        .into(),
                ));
            }
            // For the first two the server knows the kind of sign-in and
            // does not have it for this user; to one that says a parameter
            // is missing it is the password.
            Answer::Failed(41..=44 | 10 | 20 | 30) => {
                return Err(ProviderError::Other(
                    "This server only signs you in if it is sent your password itself with every \
                     request, which azmusic does not do. It may be too old for azmusic, or keep \
                     its accounts somewhere else, as in an LDAP directory."
                        .into(),
                ));
            }
            other => return Err(failure(&other, "the server's sign-in")),
        }
        let account = account(&session);
        let kept = serde_json::to_string(&Kept {
            address: session.base.to_string(),
            username: session.user.clone(),
            salt: session.salt.clone(),
            token: session.token.clone(),
        });
        *self.standing().await = Standing::SignedIn {
            session: Arc::new(session),
            confirmed: true,
        };
        let saved = match kept {
            Ok(kept) => self
                .secrets
                .save(PROVIDER_ID, &kept)
                .await
                .map_err(|error| error.to_string()),
            Err(_) => Err("it could not be written".to_owned()),
        };
        if let Err(error) = saved {
            // Signed in all the same, until azmusic closes.
            tracing::warn!(%error, "the Subsonic sign-in could not be kept for next time");
        }
        Ok(account)
    }

    /// Forgets the sign-in. There is nothing to tell the server: it made
    /// no session, and has no way to refuse the token from then on.
    async fn sign_out(&self) -> Result<()> {
        let _changing = self.changing.lock().await;
        *self.standing().await = Standing::SignedOut;
        self.secrets
            .clear(PROVIDER_ID)
            .await
            .map_err(|error| ProviderError::Other(format!("signed out, but {error}")))
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Server]
    }

    async fn home(&self) -> Result<Page> {
        let session = self.session().await?;
        let (new, recent, often, some) = tokio::try_join!(
            self.albums(&session, "newest", SHELF),
            self.albums(&session, "recent", SHELF),
            self.albums(&session, "frequent", SHELF),
            self.albums(&session, "random", SHELF),
        )?;
        let shelves = vec![
            ("Recently added", new),
            ("Recently played", recent),
            ("Played most", often),
            ("From your albums", some),
        ];
        Ok(Page {
            title: "Home".into(),
            shelves: self.shelves(&session, shelves).await,
        })
    }

    /// The API's search does not look at playlists, so those are found by
    /// their titles among all there are.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        if matches!(
            query.filter,
            Some(SearchFilter::Podcasts | SearchFilter::Episodes)
        ) {
            return Err(ProviderError::Unsupported(Capability::Podcasts));
        }
        let session = self.session().await?;
        let text = query.text.trim();
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        let most = |filter, beside_others: usize| match query.filter {
            None => beside_others,
            Some(only) if only == filter => MANY,
            Some(_) => 0,
        };
        let songs = most(SearchFilter::Tracks, SHELF);
        let albums = most(SearchFilter::Albums, 10);
        let artists = most(SearchFilter::Artists, 10);
        let playlists = most(SearchFilter::Playlists, 10);
        let found = async {
            if songs + albums + artists == 0 {
                return Ok(Value::Null);
            }
            let query = [
                ("query", text),
                ("songCount", &songs.to_string()),
                ("albumCount", &albums.to_string()),
                ("artistCount", &artists.to_string()),
            ];
            let mut answer = self.ask(&session, "search3", &query, "the search").await?;
            Ok(answer
                .get_mut("searchResult3")
                .map(Value::take)
                .unwrap_or_default())
        };
        let lists = async {
            if playlists == 0 {
                return Ok(Vec::new());
            }
            let wanted = text.to_lowercase();
            let mut rows = self.playlists(&session).await?;
            rows.retain(|row| {
                items::text(&row.value, "name")
                    .is_some_and(|name| name.to_lowercase().contains(&wanted))
            });
            rows.truncate(playlists);
            Ok(rows)
        };
        let (mut found, lists) = tokio::try_join!(found, lists)?;
        // The limits again, for a server that takes none for "as usual".
        let mut rows = |kind, name, most| {
            let mut rows = Row::listed(kind, &mut found, name);
            rows.truncate(most);
            rows
        };
        let shelves = vec![
            ("Songs", rows(Kind::Song, "song", songs)),
            ("Albums", rows(Kind::Album, "album", albums)),
            ("Artists", rows(Kind::Artist, "artist", artists)),
            ("Playlists", lists),
        ];
        Ok(SearchResults {
            top: None,
            shelves: self.shelves(&session, shelves).await,
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let row = self.song(&session, raw, &id.to_string()).await?;
        let pictures = self.pictures(&session, [&row]).await;
        self.reader(&session, &pictures)
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let what = id.to_string();
        let mut row = self
            .one(&session, "getAlbum", raw, Kind::Album, "album", &what)
            .await?;
        let songs = Row::listed(Kind::Song, &mut row.value, "song");
        // The album's own first, which its songs then share.
        let pictures = self
            .pictures(&session, std::iter::once(&row).chain(&songs))
            .await;
        let reader = self.reader(&session, &pictures);
        let album = reader.album(&row).ok_or(ProviderError::NotFound(what))?;
        Ok((album, reader.tracks(&songs)))
    }

    /// The songs are the ones the server calls the artist's top songs,
    /// which it asks another service for. Without that there are none.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let what = id.to_string();
        let mut row = self
            .one(&session, "getArtist", raw, Kind::Artist, "artist", &what)
            .await?;
        let name = items::text(&row.value, "name").unwrap_or_default();
        let count = SHELF.to_string();
        let mut top = self
            .ask_if_there(
                &session,
                "getTopSongs",
                &[("artist", &name), ("count", &count)],
            )
            .await?;
        let mut songs = top
            .as_mut()
            .and_then(|answer| answer.get_mut("topSongs"))
            .map(|found| Row::listed(Kind::Song, found, "song"))
            .unwrap_or_default();
        songs.truncate(SHELF);
        let albums = Row::listed(Kind::Album, &mut row.value, "album");
        let pictures = self
            .pictures(&session, std::iter::once(&row).chain(&songs).chain(&albums))
            .await;
        let reader = self.reader(&session, &pictures);
        let artist = reader.artist(&row).ok_or(ProviderError::NotFound(what))?;
        let shelves = [
            ("Songs", reader.items(&songs)),
            ("Albums", reader.items(&albums)),
        ];
        let page = Page {
            title: artist.name.clone(),
            shelves: shelves
                .into_iter()
                .filter(|(_, items)| !items.is_empty())
                .map(|(title, items)| Shelf {
                    title: title.into(),
                    items,
                })
                .collect(),
        };
        Ok((artist, page))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let what = id.to_string();
        let mut row = self
            .one(
                &session,
                "getPlaylist",
                raw,
                Kind::Playlist,
                "playlist",
                &what,
            )
            .await?;
        let songs = Row::listed(Kind::Song, &mut row.value, "entry");
        let pictures = self
            .pictures(&session, std::iter::once(&row).chain(&songs))
            .await;
        let reader = self.reader(&session, &pictures);
        let playlist = reader.playlist(&row).ok_or(ProviderError::NotFound(what))?;
        Ok((playlist, reader.tracks(&songs)))
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        // Signed out comes first: it is what the caller can do something
        // about.
        let session = self.session().await?;
        let mut rows = match section {
            LibrarySection::Playlists => self.playlists(&session).await?,
            LibrarySection::Tracks => self.songs(&session).await?,
            LibrarySection::Albums => self.albums(&session, "newest", MOST_OF_LIBRARY).await?,
            LibrarySection::Artists => {
                let mut answer = match self.send(&session, "getArtists", &[]).await? {
                    Answer::Done(answer) => answer,
                    // How Navidrome says that there are none.
                    Answer::Failed(NOT_FOUND) => Value::Null,
                    other => return Err(failure(&other, "the artists")),
                };
                answer
                    .get_mut("artists")
                    .map(|found| items::taken(found, "index"))
                    .unwrap_or_default()
                    .iter_mut()
                    .flat_map(|letter| Row::listed(Kind::Artist, letter, "artist"))
                    .collect()
            }
            LibrarySection::Liked => self
                .ask(&session, "getStarred2", &[], "the starred songs")
                .await?
                .get_mut("starred2")
                .map(|found| Row::listed(Kind::Song, found, "song"))
                .unwrap_or_default(),
            LibrarySection::History => {
                return Err(ProviderError::Unsupported(Capability::History));
            }
            LibrarySection::Podcasts => {
                return Err(ProviderError::Unsupported(Capability::Podcasts));
            }
            LibrarySection::Uploads => {
                return Err(ProviderError::Unsupported(Capability::Uploads));
            }
        };
        if rows.len() >= MOST_OF_LIBRARY {
            tracing::info!(read = rows.len(), "a Subsonic list may have been cut short");
            rows.truncate(MOST_OF_LIBRARY);
        }
        let pictures = self.pictures(&session, &rows).await;
        Ok(self.reader(&session, &pictures).items(&rows))
    }

    /// A star is a like. The API has nothing that is a dislike, only stars
    /// from one to five that other clients show as just that, so a dislike
    /// takes the like back and is not itself remembered.
    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        let endpoint = if status == LikeStatus::Liked {
            "star"
        } else {
            "unstar"
        };
        self.ask(&session, endpoint, &[("id", raw)], &track.to_string())
            .await?;
        Ok(())
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        // Who is asking matters before what for: an id nobody signed in
        // could have been given is not worth a different answer.
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        let songs = self.raws(tracks)?;
        self.add_songs(&session, raw, &songs, &playlist.to_string())
            .await
    }

    /// The server removes places on a playlist, not songs, so the playlist
    /// is read to find where the songs are. A song that is on it twice
    /// goes from both.
    ///
    /// The places are given from the last to the first. Then it does not
    /// matter whether a server counts each as the playlist was or as it
    /// has become, nor that many go in several requests.
    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        let songs = self.raws(tracks)?;
        let what = playlist.to_string();
        let row = self
            .one(
                &session,
                "getPlaylist",
                raw,
                Kind::Playlist,
                "playlist",
                &what,
            )
            .await?;
        // Every entry counts for its place, whatever it is.
        let entries = items::list(&row.value, "entry");
        let places: Vec<String> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                items::text(entry, "id").is_some_and(|id| songs.contains(&id.as_str()))
            })
            .map(|(place, _)| place.to_string())
            .rev()
            .collect();
        if places.is_empty() {
            return Ok(());
        }
        // A server that keeps back an entry, say of a file that is gone,
        // would have every place after it be another's.
        let count = items::number(&row.value, "songCount");
        if count.is_some_and(|count| count != entries.len() as u64) {
            return Err(ProviderError::Other(
                "The server does not list everything on this playlist, so azmusic cannot tell \
                 which song it would remove. Remove it on the server's own page."
                    .into(),
            ));
        }
        for some in places.chunks(IDS_AT_A_TIME) {
            let changes = some
                .iter()
                .map(|place| ("songIndexToRemove", place.as_str()))
                .collect();
            self.update_playlist(&session, raw, changes, &what).await?;
        }
        Ok(())
    }

    /// The API makes a playlist from a name and songs, and takes the rest
    /// as a change to it. It has nothing between a playlist for its owner
    /// and one every user of the server sees; an unlisted one is made for
    /// its owner.
    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        let session = self.session().await?;
        let title = title_of(&new.title)?;
        let songs = self.raws(&new.tracks)?;
        let (first, rest) = songs.split_at(songs.len().min(IDS_AT_A_TIME));
        let mut query = vec![("name", title)];
        query.extend(first.iter().map(|song| ("songId", *song)));
        let mut answer = self
            .ask(&session, "createPlaylist", &query, "the playlists")
            .await?;
        let row = answer
            .get_mut("playlist")
            .map(|made| Row::new(Kind::Playlist, made.take()));
        let Some((row, raw)) = row.and_then(|row| row.id().map(|id| (row, id))) else {
            // As servers did before version 1.14 of the API.
            return Err(ProviderError::Incompatible(
                "the playlist was made, but the server did not say which it is".into(),
            ));
        };
        let id = PlaylistId::new(self.id.clone(), raw.as_str())
            .map_err(|_| ProviderError::Incompatible("the new playlist has no id".into()))?;
        self.add_songs(&session, &raw, rest, "the new playlist")
            .await?;

        let public = new.privacy == PlaylistPrivacy::Public;
        let is_public = items::flag(&row.value, "public").unwrap_or(false);
        let description = new.description.trim();
        let mut changes = Vec::new();
        if !description.is_empty() {
            changes.push(("comment", description));
        }
        if public != is_public {
            changes.push(("public", if public { "true" } else { "false" }));
        }
        if !changes.is_empty()
            && let Err(error) = self
                .update_playlist(&session, &raw, changes, "the new playlist")
                .await
        {
            if is_public && !public {
                return Err(ProviderError::Other(
                    "The playlist was made, but the server shows it to all of its users and did \
                     not let that be changed."
                        .into(),
                ));
            }
            tracing::warn!(%error, "a new playlist was made without its description or privacy");
        }
        Ok(Playlist {
            id,
            title: title.to_owned(),
            owner: Some(session.user.clone()),
            track_count: u32::try_from(songs.len()).ok(),
            artwork: Default::default(),
            editable: true,
        })
    }

    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        let mut changes = Vec::new();
        if let Some(title) = title {
            changes.push(("name", title_of(title)?));
        }
        if let Some(description) = description {
            changes.push(("comment", description.trim()));
        }
        if !changes.is_empty() {
            self.update_playlist(&session, raw, changes, &playlist.to_string())
                .await?;
        }
        Ok(())
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        self.ask(
            &session,
            "deletePlaylist",
            &[("id", raw)],
            &playlist.to_string(),
        )
        .await?;
        Ok(())
    }

    /// Says that the track was played, as it starts: the core tells a
    /// provider then and not again. The server counts the play, and passes
    /// it on to wherever the user has it send them.
    async fn report_played(&self, track: &TrackId) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(track.provider(), track.raw())?;
        let query = [("id", raw), ("submission", "true")];
        match self.send(&session, "scrobble", &query).await? {
            Answer::Done(_) | Answer::Empty => Ok(()),
            other => Err(failure(&other, &track.to_string())),
        }
    }

    /// By the song's id from a server that can, and by its artist and
    /// title from any other.
    async fn lyrics(&self, track: &TrackId) -> Result<Option<Lyrics>> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        if self.has_extension(&session, SONG_LYRICS).await? {
            return match self
                .send(&session, "getLyricsBySongId", &[("id", raw)])
                .await?
            {
                Answer::Done(answer) => Ok(items::structured_lyrics(&answer)),
                Answer::Failed(NOT_FOUND) => Ok(None),
                other => Err(failure(&other, "the lyrics")),
            };
        }
        let row = self.song(&session, raw, &track.to_string()).await?;
        let (Some(artist), Some(title)) = (
            items::text(&row.value, "artist"),
            items::text(&row.value, "title"),
        ) else {
            return Ok(None);
        };
        let answer = self
            .ask_if_there(
                &session,
                "getLyrics",
                &[("artist", &artist), ("title", &title)],
            )
            .await?;
        Ok(answer.and_then(|answer| items::plain_lyrics(&answer, &artist, &title)))
    }

    /// What the server finds similar to the track, or else to its artist.
    /// Most servers ask another service, and find nothing without it.
    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        let raw = self.raw(seed.provider(), seed.raw())?;
        let session = self.session().await?;
        let similar = async |endpoint: &str, name: &str, id: &str| {
            let mut answer = self
                .ask_if_there(&session, endpoint, &[("id", id), ("count", RADIO)])
                .await?;
            let mut rows = answer
                .as_mut()
                .and_then(|answer| answer.get_mut(name))
                .map(|found| Row::listed(Kind::Song, found, "song"))
                .unwrap_or_default();
            rows.retain(|row| row.id().as_deref() != Some(raw));
            Ok::<_, ProviderError>(rows)
        };
        let mut rows = similar("getSimilarSongs", "similarSongs", raw).await?;
        if rows.is_empty() {
            let song = self.song(&session, raw, &seed.to_string()).await?;
            if let Some(artist) = items::text(&song.value, "artistId") {
                rows = similar("getSimilarSongs2", "similarSongs2", &artist).await?;
            }
        }
        let pictures = self.pictures(&session, &rows).await;
        Ok(self.reader(&session, &pictures).tracks(&rows))
    }
}
