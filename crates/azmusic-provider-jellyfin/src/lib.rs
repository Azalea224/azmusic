// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Jellyfin provider: the music library of a Jellyfin server the user
//! runs, or has an account on, through the server's own HTTP API.
//!
//! - Signing in takes the server's address, a user name and a password
//!   (`address` has the rule for what counts as an address). The password
//!   is sent once, for an access token, and forgotten. The address, the
//!   token, the user's id and name, and a random id for this installation
//!   are kept in the [`SecretStore`] the provider is given.
//! - Nothing works signed out: without a sign-in there is no server.
//! - The token goes in the `Authorization` header, never in an address
//!   (`api`). That holds for the audio too, whose header the audio engine
//!   sends. Pictures need no token.
//! - A song is saved as the file the server has, with its cover (`save`).
//! - A favourite is a like, and Jellyfin's thumbs-down is a dislike.
//! - Lists are read a page at a time and up to a limit, since a server
//!   can hold any amount of music.
//!
//! **None of this has met a real server.** It was written on 2026-12-24
//! from the API description Jellyfin publishes (version 12.4.0) and from
//! the server's source, and is tested against a stand-in that answers in
//! the shapes those give. Jellyfin 10.9 is the oldest it accepts, because
//! that is where the paths it uses were found to begin.
//!
//! azmusic is not affiliated with or endorsed by the Jellyfin project.

mod address;
mod api;
mod items;
mod save;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, LikeStatus, Lyrics, Page, Playlist, PlaylistId,
    ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Account, AudioQuality, AuthState, Capabilities, Capability, Credentials, LibrarySection,
    NewPlaylist, Playback, PlaylistPrivacy, Provider, ProviderError, ResolveOptions, Result,
    SaveTarget, SavedFile, SecretStore, SignInMethod, StreamDescriptor,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::Url;

use api::{Ask, Http, Reply, Session};
use items::{Reader, Row, Source, UserData};
use save::{Limits, Workplace};

/// The provider id that prefixes every Jellyfin item id, and the name the
/// sign-in is kept under.
pub const PROVIDER_ID: &str = "jellyfin";

/// How many items are asked for at a time.
const PAGE: usize = 200;

/// The most of one part of the library that is read. What is cut off is
/// what was added longest ago, except for artists and playlists, which
/// come by name.
const MOST_OF_LIBRARY: usize = 2_000;

/// The most tracks of one album or playlist that are read.
const MOST_OF_LIST: usize = 5_000;

/// How many ids go into one address when a playlist is changed. An id is
/// 32 characters and servers refuse an address of some eight thousand.
const IDS_AT_A_TIME: usize = 100;

/// How long a shelf is on the home page and an artist's page.
const SHELF: usize = 20;

/// How many tracks follow a track as its radio.
const RADIO: usize = 50;

/// What a small stream is limited to, in bits a second.
const SMALL: u32 = 128_000;

/// What is kept in the [`SecretStore`], as JSON.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// Random, made once. The server tells installations apart by it, and
    /// signing in again as the same user replaces the old token.
    device_id: Option<String>,
    sign_in: Option<KeptSignIn>,
}

#[derive(Serialize, Deserialize)]
struct KeptSignIn {
    address: String,
    token: String,
    user_id: String,
    account: Account,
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
        account: Account,
        /// Whether the server has said in this run that the token holds.
        confirmed: bool,
    },
    /// The server no longer takes the token.
    Expired,
}

impl Standing {
    fn auth_state(&self) -> AuthState {
        match self {
            Self::Unread | Self::SignedOut => AuthState::SignedOut,
            Self::SignedIn { account, .. } => AuthState::SignedIn(account.clone()),
            Self::Expired => AuthState::Expired,
        }
    }
}

#[derive(Default)]
struct State {
    standing: Standing,
    device_id: Option<String>,
}

/// The Jellyfin provider. See the crate's own words for what it does.
pub struct JellyfinProvider {
    id: ProviderId,
    http: Http,
    secrets: Arc<dyn SecretStore>,
    state: Mutex<State>,
    /// Held through a sign-in or a sign-out, so that two do not mix.
    changing: Mutex<()>,
    /// What a server is held to while a song is saved.
    limits: Limits,
}

impl std::fmt::Debug for JellyfinProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JellyfinProvider").finish_non_exhaustive()
    }
}

/// A page of items as the server gives one.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listed {
    items: Vec<Value>,
    #[serde(default)]
    total_record_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    id: String,
    name: String,
    primary_image_tag: Option<String>,
}

impl User {
    fn account(&self, base: &Url) -> Account {
        Account {
            name: self.name.clone(),
            avatar_url: self.primary_image_tag.as_deref().map(|tag| {
                api::endpoint(base, &["UserImage"], &[("userId", &self.id), ("tag", tag)]).into()
            }),
            premium: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SignedIn {
    user: User,
    access_token: String,
}

/// Which items to list, and how many.
struct Wanted<'a> {
    path: &'a [&'a str],
    query: &'a [(&'a str, &'a str)],
    most: usize,
}

impl JellyfinProvider {
    /// A provider that keeps its sign-in in `secrets`, and looks there for
    /// one from an earlier run the first time it is asked for anything.
    /// Fails only when the system's encryption library cannot be used.
    pub fn new(secrets: Arc<dyn SecretStore>) -> Result<Self> {
        Ok(Self {
            id: ProviderId::new(PROVIDER_ID)
                .map_err(|error| ProviderError::Other(error.to_string()))?,
            http: Http::new()?,
            secrets,
            state: Mutex::default(),
            changing: Mutex::default(),
            limits: Limits::default(),
        })
    }

    /// The state, with what an earlier run kept taken up.
    async fn state(&self) -> tokio::sync::MutexGuard<'_, State> {
        let mut state = self.state.lock().await;
        if matches!(state.standing, Standing::Unread) {
            let kept = match self.secrets.load(PROVIDER_ID).await {
                Ok(kept) => kept
                    .and_then(|text| serde_json::from_str::<Kept>(&text).ok())
                    .unwrap_or_default(),
                Err(error) => {
                    tracing::warn!(%error, "could not look for a saved Jellyfin sign-in");
                    Kept::default()
                }
            };
            state.standing = kept
                .sign_in
                .and_then(|sign_in| {
                    Some(Standing::SignedIn {
                        session: Arc::new(Session {
                            base: Url::parse(&sign_in.address).ok()?,
                            token: sign_in.token,
                            user_id: items::item_id(&sign_in.user_id)?,
                            device_id: kept.device_id.clone()?,
                        }),
                        account: sign_in.account,
                        confirmed: false,
                    })
                })
                .unwrap_or(Standing::SignedOut);
            state.device_id = kept.device_id;
        }
        state
    }

    /// Who is signed in, for a request that cannot be made as nobody.
    async fn session(&self) -> Result<Arc<Session>> {
        match &self.state().await.standing {
            Standing::SignedIn { session, .. } => Ok(session.clone()),
            Standing::Expired => Err(ProviderError::AuthExpired),
            Standing::Unread | Standing::SignedOut => Err(ProviderError::AuthRequired),
        }
    }

    /// Changes where the provider stands, unless `session` has been
    /// replaced since the question that led here was asked. Gives where it
    /// stands after that.
    async fn settle(&self, session: &Arc<Session>, standing: Standing) -> Standing {
        let mut state = self.state().await;
        if matches!(&state.standing, Standing::SignedIn { session: now, .. } if Arc::ptr_eq(now, session))
        {
            state.standing = standing;
        }
        state.standing.clone()
    }

    /// Makes a request as `session` and gives the reply whatever its
    /// status, except for what means the same everywhere.
    async fn send(&self, session: &Arc<Session>, ask: Ask<'_>) -> Result<Reply> {
        let reply = self
            .http
            .send(&session.base, Some(&session.authorization()), ask)
            .await?;
        self.look_at(session, reply.status).await?;
        Ok(reply)
    }

    /// Fails for a status that means the same whatever was asked.
    async fn look_at(&self, session: &Arc<Session>, status: StatusCode) -> Result<()> {
        match status.as_u16() {
            401 => Err(self.refused(session).await),
            429 => Err(ProviderError::RateLimited),
            502..=504 => Err(api::not_ready()),
            300..=399 => Err(ProviderError::Other(
                "The Jellyfin server has moved. Sign in again with its new address.".into(),
            )),
            _ => Ok(()),
        }
    }

    /// What a 401 means. Jellyfin gives one for a token that no longer
    /// holds, and also for things this user may not do, so the server is
    /// asked who the token belongs to before anyone is told to sign in
    /// again.
    ///
    /// The answer may come after the user has signed in afresh or out, and
    /// then says nothing about that: the error is not
    /// [`ProviderError::AuthExpired`] then, which whoever asked takes to be
    /// about the account signed in now.
    async fn refused(&self, session: &Arc<Session>) -> ProviderError {
        match self.whoami(session).await {
            Ok(Some(_)) => not_allowed(),
            Ok(None) => match self.settle(session, Standing::Expired).await {
                // Also for the second of two requests refused at once.
                Standing::Expired => {
                    tracing::warn!("the Jellyfin server no longer accepts the sign-in");
                    ProviderError::AuthExpired
                }
                _ => {
                    tracing::debug!("the Jellyfin server refused a sign-in that is no longer used");
                    ProviderError::Other(
                        "Your sign-in changed while the Jellyfin server was being asked. Try \
                         again."
                            .into(),
                    )
                }
            },
            Err(error) => error,
        }
    }

    /// Whom the server says the token belongs to. `None` when it does not
    /// take the token.
    async fn whoami(&self, session: &Session) -> Result<Option<User>> {
        let reply = self
            .http
            .send(
                &session.base,
                Some(&session.authorization()),
                Ask::get(&["Users", "Me"]),
            )
            .await?;
        match reply.status {
            StatusCode::UNAUTHORIZED => Ok(None),
            status if status.is_success() => reply.json().map(Some),
            status => Err(failure(status, "the signed-in user")),
        }
    }

    /// Makes a request that has to succeed. `what` names what was asked
    /// for, should it not be there.
    async fn ask(&self, session: &Arc<Session>, ask: Ask<'_>, what: &str) -> Result<Reply> {
        let reply = self.send(session, ask).await?;
        if reply.status.is_success() {
            Ok(reply)
        } else {
            Err(failure(reply.status, what))
        }
    }

    /// Reads a list a page at a time, up to the limit it is given.
    async fn list(
        &self,
        session: &Arc<Session>,
        wanted: Wanted<'_>,
        what: &str,
    ) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        let mut start = 0;
        while start < wanted.most {
            let limit = PAGE.min(wanted.most - start).to_string();
            let from = start.to_string();
            let mut query = vec![
                ("userId", session.user_id.as_str()),
                ("startIndex", from.as_str()),
                ("limit", limit.as_str()),
            ];
            query.extend_from_slice(wanted.query);
            let page: Listed = self
                .ask(session, Ask::get(wanted.path).with(&query), what)
                .await?
                .json()?;
            let got = page.items.len();
            rows.extend(items::rows(page.items));
            start += got;
            if got == 0 || start >= page.total_record_count {
                return Ok(rows);
            }
        }
        // A shelf is meant to be short; a list that long is worth a line.
        if wanted.most > PAGE {
            tracing::info!(read = start, "a Jellyfin list was cut short");
        }
        Ok(rows)
    }

    /// Lists the items of one kind in the whole library.
    async fn all(
        &self,
        session: &Arc<Session>,
        kind: &str,
        query: &[(&str, &str)],
        most: usize,
    ) -> Result<Vec<Row>> {
        let mut whole = vec![("recursive", "true"), ("includeItemTypes", kind)];
        whole.extend_from_slice(query);
        self.list(
            session,
            Wanted {
                path: &["Items"],
                query: &whole,
                most,
            },
            "this part of the library",
        )
        .await
    }

    /// One item, whatever it is.
    async fn row(&self, session: &Arc<Session>, raw: &str, what: &str) -> Result<Row> {
        self.ask(
            session,
            Ask::get(&["Items", raw]).with(&[("userId", &session.user_id)]),
            what,
        )
        .await?
        .json()
    }

    fn reader<'a>(&'a self, session: &'a Session) -> Reader<'a> {
        Reader {
            provider: &self.id,
            base: &session.base,
        }
    }

    /// The cover of a track the server has just told of, for saving with
    /// it. `None` for whatever goes wrong: a song without its cover is
    /// still the song.
    async fn cover(&self, session: &Session, known: &Track) -> Option<save::Cover> {
        let address = &known.artwork.best_for(items::LARGEST_COVER)?.url;
        let url = Url::parse(address).ok()?;
        match self.http.picture(url, &session.authorization()).await {
            Ok(picture) => {
                let bytes = picture?;
                let ending = items::picture_ending(&bytes)?;
                Some((bytes, ending))
            }
            Err(error) => {
                tracing::debug!(%error, "a saved song goes without its cover");
                None
            }
        }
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

    /// The rows of a playlist, in order.
    async fn playlist_rows(
        &self,
        session: &Arc<Session>,
        raw: &str,
        what: &str,
    ) -> Result<Vec<Row>> {
        self.list(
            session,
            Wanted {
                path: &["Playlists", raw, "Items"],
                query: &[],
                most: MOST_OF_LIST,
            },
            what,
        )
        .await
    }

    /// Whether the signed-in user may change a playlist: their own, or
    /// one shared with them for editing.
    async fn may_edit(&self, session: &Arc<Session>, raw: &str) -> Result<bool> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Permission {
            can_edit: bool,
        }
        let reply = self
            .send(
                session,
                Ask::get(&["Playlists", raw, "Users", &session.user_id]),
            )
            .await?;
        // Someone else's playlist is a 403, or a 404 when it is open to
        // everyone to read.
        if !reply.status.is_success() {
            return Ok(false);
        }
        Ok(reply.json::<Permission>()?.can_edit)
    }

    /// Tells a server that a token is done with. It is not worth failing
    /// for: the token is forgotten here either way.
    async fn revoke(&self, session: &Session) {
        let told = self
            .http
            .send(
                &session.base,
                Some(&session.authorization()),
                Ask::post(&["Sessions", "Logout"]),
            )
            .await;
        match told {
            Ok(reply) if reply.status.is_success() || reply.status == StatusCode::UNAUTHORIZED => {}
            Ok(reply) => tracing::warn!(
                status = reply.status.as_u16(),
                "the Jellyfin server did not end the session"
            ),
            Err(error) => {
                tracing::warn!(%error, "could not tell the Jellyfin server to end the session");
            }
        }
    }

    async fn keep(&self, kept: &Kept) -> Result<(), String> {
        let text = serde_json::to_string(kept).map_err(|_| "it could not be written".to_owned())?;
        self.secrets
            .save(PROVIDER_ID, &text)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Where a track's file is, as the server has it.
fn file_address(session: &Session, raw: &str, source: &Source) -> Url {
    let mut query = vec![("deviceId", session.device_id.as_str())];
    if let Some(id) = &source.id {
        query.push(("mediaSourceId", id));
    }
    query.push(("static", "true"));
    api::endpoint(&session.base, &["Audio", raw, "stream"], &query)
}

/// The file behind a track: the first, where there are several versions.
fn source_of(row: &Row) -> Result<&Source> {
    row.media_sources
        .as_ref()
        .and_then(|sources| sources.first())
        .ok_or_else(|| ProviderError::Unplayable("the server has no file for it".into()))
}

/// What a status that is not a success comes to.
fn failure(status: StatusCode, what: &str) -> ProviderError {
    match status.as_u16() {
        401 | 403 => not_allowed(),
        404 => ProviderError::NotFound(what.to_owned()),
        429 => ProviderError::RateLimited,
        502..=504 => api::not_ready(),
        code => ProviderError::Incompatible(format!("the Jellyfin server answered with {code}")),
    }
}

fn not_allowed() -> ProviderError {
    ProviderError::Other("The Jellyfin server does not let this account do that.".into())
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

/// Sixteen random bytes from the system, in hexadecimal.
fn new_device_id() -> Result<String> {
    let mut bytes = [0_u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(|_| ProviderError::Other("the system gave no random numbers".into()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Shelves for a page, the empty ones left out.
fn shelves(shelves: Vec<(&str, Vec<Item>)>) -> Vec<Shelf> {
    shelves
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(title, items)| Shelf {
            title: title.to_owned(),
            items,
        })
        .collect()
}

#[async_trait]
impl Provider for JellyfinProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Jellyfin"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::History)
            .with(Capability::Rating)
            .with(Capability::PlaylistEditing)
            .with(Capability::Lyrics)
            .with(Capability::Radio)
            .with(Capability::PlayReporting)
            .with(Capability::Saving)
    }

    /// Finds the audio.
    ///
    /// The file is asked for as it is (`/Audio/{id}/stream` with
    /// `static=true`): mpv plays whatever a library holds, seeking works,
    /// and the server has nothing to convert. Only for the low quality,
    /// and only when the file is larger than that, is the server asked to
    /// make it smaller, through `/Audio/{id}/universal`, as HLS because
    /// the other way it streams what it converts cannot be seeked in.
    ///
    /// The address does not run out; it works for as long as the token
    /// in the header does.
    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        let row = self.row(&session, raw, &track.to_string()).await?;
        let known = self
            .reader(&session)
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(track.to_string()))?;
        let source = source_of(&row)?;
        let mut stream = StreamDescriptor::from_url("");
        let smaller = options.quality == AudioQuality::Low
            && source.bitrate.is_none_or(|bitrate| bitrate > SMALL);
        let url = if smaller {
            let limit = SMALL.to_string();
            let mut query = vec![("deviceId", session.device_id.as_str())];
            if let Some(id) = &source.id {
                query.push(("mediaSourceId", id));
            }
            query.extend([
                ("userId", session.user_id.as_str()),
                ("container", "ts|aac"),
                ("audioCodec", "aac"),
                ("transcodingContainer", "ts"),
                ("transcodingProtocol", "hls"),
                ("maxStreamingBitrate", &limit),
            ]);
            stream.codec = Some("aac".into());
            stream.bitrate_kbps = Some(SMALL / 1000);
            api::endpoint(&session.base, &["Audio", raw, "universal"], &query)
        } else {
            stream.codec = source.codec();
            stream.bitrate_kbps = source.bitrate.map(|bitrate| bitrate / 1000);
            file_address(&session, raw, source)
        };
        stream.url = url.into();
        stream.duration = known.duration;
        stream
            .headers
            .insert("Authorization".into(), session.authorization());
        Ok(Playback::Stream(stream))
    }

    /// Saves the file the server has, and the track's cover.
    ///
    /// It is always the original, whatever quality is asked for: there is
    /// nothing better to be had, and a copy to keep is not the place to
    /// lose some of it. The quality a stream is limited to is about the
    /// line it goes over.
    ///
    /// It is asked for through `/Items/{id}/Download` and not as
    /// [`Self::playback`] asks: whoever runs the server can switch
    /// downloads off for an account, and that is not to be got around by
    /// way of the stream. A 403 is taken to say so.
    ///
    /// Only the id of `track` is used. The rest, where its cover is
    /// included, is asked of the server again: the key goes along, and an
    /// address from anywhere else must not get it.
    ///
    /// Like the rest of this crate, this has not met a real server. The
    /// download path and what its 403 means were written from memory too,
    /// and not checked against the API description.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<SavedFile> {
        let raw = self.raw(track.id.provider(), track.id.raw())?;
        let session = self.session().await?;
        let what = track.id.to_string();
        let row = self.row(&session, raw, &what).await?;
        let known = self
            .reader(&session)
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(what.clone()))?;
        let source = source_of(&row)?;

        let mut incoming = self
            .http
            .open(
                api::endpoint(&session.base, &["Items", raw, "Download"], &[]),
                &session.authorization(),
                self.limits.stall,
            )
            .await?;
        self.look_at(&session, incoming.status()).await?;
        if incoming.status() == StatusCode::FORBIDDEN {
            return Err(ProviderError::Other(
                "The Jellyfin server does not let this account save songs.".into(),
            ));
        }
        // A part of the file, which nobody asked for, will not do either.
        if incoming.status() != StatusCode::OK {
            return Err(failure(incoming.status(), &what));
        }
        let begun = incoming.beginning().await?;
        let kind = incoming.kind();
        if save::is_document(&kind, &begun) {
            return Err(ProviderError::Incompatible(
                "the Jellyfin server sent something other than the song".into(),
            ));
        }
        let audio = save::place(target, source.container.as_deref(), &kind)?;
        let workplace = Workplace::new(target)?;
        workplace
            .take_in(&mut incoming, begun, self.limits.most)
            .await?;
        let cover = self.cover(&session, &known).await;
        workplace.finish(target, audio, cover).await
    }

    /// Answers from what is kept, and asks the server once in a run
    /// whether that still holds. A server that cannot be reached has not
    /// said otherwise, so the user stays signed in and it is asked again
    /// the next time. If the user signs in or out while it is asked, the
    /// answer is about that and not about what was kept.
    async fn auth_state(&self) -> AuthState {
        let standing = self.state().await.standing.clone();
        let Standing::SignedIn {
            session,
            confirmed: false,
            ..
        } = standing
        else {
            return standing.auth_state();
        };
        let now = match self.whoami(&session).await {
            Ok(Some(user)) => {
                let account = user.account(&session.base);
                let standing = Standing::SignedIn {
                    session: session.clone(),
                    account,
                    confirmed: true,
                };
                self.settle(&session, standing).await
            }
            Ok(None) => {
                tracing::warn!("the saved Jellyfin sign-in is no longer accepted");
                self.settle(&session, Standing::Expired).await
            }
            Err(error) => {
                tracing::warn!(%error, "could not check the saved Jellyfin sign-in yet");
                self.state().await.standing.clone()
            }
        };
        now.auth_state()
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let Credentials::Server {
            address,
            username,
            password,
        } = credentials
        else {
            return Err(ProviderError::Other(
                "Jellyfin is signed in to with the server's address, a user name and a password."
                    .into(),
            ));
        };
        let username = username.trim();
        if username.is_empty() {
            return Err(ProviderError::Other(
                "Type your user name on the Jellyfin server.".into(),
            ));
        }
        let _changing = self.changing.lock().await;
        let base = self.http.find_server(&address).await?;
        let device_id = match self.state().await.device_id.clone() {
            Some(id) => id,
            None => new_device_id()?,
        };
        let reply = self
            .http
            .send(
                &base,
                Some(&api::authorization(&device_id, None)),
                Ask::post(&["Users", "AuthenticateByName"])
                    .sending(json!({ "Username": username, "Pw": password })),
            )
            .await?;
        // It is not needed again, whatever the answer.
        drop(password);
        match reply.status.as_u16() {
            200..=299 => {}
            401 => {
                return Err(ProviderError::Other(
                    "The Jellyfin server does not take this user name and password.".into(),
                ));
            }
            403 => {
                return Err(ProviderError::Other(
                    "The Jellyfin server does not let this user sign in here. The account may be \
                     switched off, or signed in on too many devices."
                        .into(),
                ));
            }
            _ => return Err(failure(reply.status, "the server's sign-in")),
        }
        let signed_in: SignedIn = reply.json()?;
        let user_id = items::item_id(&signed_in.user.id)
            .filter(|_| !signed_in.access_token.is_empty())
            .ok_or_else(|| {
                ProviderError::Incompatible("the server's sign-in said nothing useful".into())
            })?;
        let account = signed_in.user.account(&base);
        let session = Arc::new(Session {
            base,
            token: signed_in.access_token,
            user_id,
            device_id: device_id.clone(),
        });
        let before = {
            let mut state = self.state().await;
            state.device_id = Some(device_id.clone());
            std::mem::replace(
                &mut state.standing,
                Standing::SignedIn {
                    session: session.clone(),
                    account: account.clone(),
                    confirmed: true,
                },
            )
        };
        let kept = Kept {
            device_id: Some(device_id),
            sign_in: Some(KeptSignIn {
                address: session.base.to_string(),
                token: session.token.clone(),
                user_id: session.user_id.clone(),
                account: account.clone(),
            }),
        };
        if let Err(error) = self.keep(&kept).await {
            // Signed in all the same, until azmusic closes.
            tracing::warn!(%error, "the Jellyfin sign-in could not be kept for next time");
        }
        // The server replaces its own token when the same user signs in
        // again; any other would be left valid with nobody holding it.
        if let Standing::SignedIn { session: old, .. } = before
            && (old.base != session.base || old.user_id != session.user_id)
        {
            self.revoke(&old).await;
        }
        Ok(account)
    }

    /// Forgets the sign-in first and tells the server second, so that a
    /// server that is away cannot keep anyone signed in.
    async fn sign_out(&self) -> Result<()> {
        let _changing = self.changing.lock().await;
        let (before, device_id) = {
            let mut state = self.state().await;
            let before = std::mem::replace(&mut state.standing, Standing::SignedOut);
            (before, state.device_id.clone())
        };
        let forgotten = match device_id {
            Some(_) => {
                self.keep(&Kept {
                    device_id,
                    sign_in: None,
                })
                .await
            }
            None => self
                .secrets
                .clear(PROVIDER_ID)
                .await
                .map_err(|error| error.to_string()),
        };
        if let Standing::SignedIn { session, .. } = before {
            self.revoke(&session).await;
        }
        forgotten.map_err(|error| ProviderError::Other(format!("signed out, but {error}")))
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Server]
    }

    async fn home(&self) -> Result<Page> {
        let session = self.session().await?;
        let (new, played, liked) = tokio::try_join!(
            self.all(&session, items::ALBUM, &NEWEST_FIRST, SHELF),
            self.all(&session, items::TRACK, &LAST_PLAYED_FIRST, SHELF),
            self.all(&session, items::TRACK, &FAVOURITES, SHELF),
        )?;
        let reader = self.reader(&session);
        Ok(Page {
            title: "Home".into(),
            shelves: shelves(vec![
                ("Recently added", reader.items(&new)),
                ("Recently played", reader.items(&played)),
                ("Favourites", reader.items(&liked)),
            ]),
        })
    }

    /// Artists are asked for at `/Artists`, which Jellyfin 12 marks as on
    /// its way out. By the server's source `/Items` leaves out the artists
    /// that have no folder of their own, and nothing else lists them all.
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
        let most = |filter, beside_others| match query.filter {
            None => beside_others,
            Some(only) if only == filter => PAGE,
            Some(_) => 0,
        };
        let term = [("searchTerm", text)];
        let lists = [("searchTerm", text), ("fields", PLAYLIST_FIELDS)];
        let (tracks, albums, artists, playlists) = tokio::try_join!(
            self.all(
                &session,
                items::TRACK,
                &term,
                most(SearchFilter::Tracks, SHELF)
            ),
            self.all(
                &session,
                items::ALBUM,
                &term,
                most(SearchFilter::Albums, 10)
            ),
            self.list(
                &session,
                Wanted {
                    path: &["Artists"],
                    query: &term,
                    most: most(SearchFilter::Artists, 10),
                },
                "the artists",
            ),
            self.all(
                &session,
                items::PLAYLIST,
                &lists,
                most(SearchFilter::Playlists, 10)
            ),
        )?;
        let reader = self.reader(&session);
        Ok(SearchResults {
            top: None,
            shelves: shelves(vec![
                ("Songs", reader.items(&tracks)),
                ("Albums", reader.items(&albums)),
                ("Artists", reader.items(&artists)),
                ("Playlists", reader.items(&playlists)),
            ]),
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let row = self.row(&session, raw, &id.to_string()).await?;
        self.reader(&session)
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let row = self.row(&session, raw, &id.to_string()).await?;
        let album = self
            .reader(&session)
            .album(&row)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let query = [
            ("parentId", raw),
            ("sortBy", "ParentIndexNumber,IndexNumber,SortName"),
        ];
        let rows = self
            .all(&session, items::TRACK, &query, MOST_OF_LIST)
            .await?;
        Ok((album, self.reader(&session).tracks(&rows)))
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let row = self.row(&session, raw, &id.to_string()).await?;
        let artist = self
            .reader(&session)
            .artist(&row)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let songs = [
            ("artistIds", raw),
            ("sortBy", "PlayCount,SortName"),
            ("sortOrder", "Descending,Ascending"),
        ];
        let newest = [
            ("sortBy", "ProductionYear,SortName"),
            ("sortOrder", "Descending,Ascending"),
        ];
        let own = [("albumArtistIds", raw), newest[0], newest[1]];
        let others = [("contributingArtistIds", raw), newest[0], newest[1]];
        let (songs, own, others) = tokio::try_join!(
            self.all(&session, items::TRACK, &songs, SHELF),
            self.all(&session, items::ALBUM, &own, PAGE),
            self.all(&session, items::ALBUM, &others, PAGE),
        )?;
        let reader = self.reader(&session);
        let page = Page {
            title: artist.name.clone(),
            shelves: shelves(vec![
                ("Songs", reader.items(&songs)),
                ("Albums", reader.items(&own)),
                ("Appears on", reader.items(&others)),
            ]),
        };
        Ok((artist, page))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        let raw = self.raw(id.provider(), id.raw())?;
        let session = self.session().await?;
        let what = id.to_string();
        let row = self.row(&session, raw, &what).await?;
        let mut playlist = self
            .reader(&session)
            .playlist(&row)
            .ok_or_else(|| ProviderError::NotFound(what.clone()))?;
        let (rows, editable) = tokio::try_join!(
            self.playlist_rows(&session, raw, &what),
            self.may_edit(&session, raw),
        )?;
        playlist.editable = editable;
        Ok((playlist, self.reader(&session).tracks(&rows)))
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        // Signed out comes first: it is what the caller can do something
        // about.
        let session = self.session().await?;
        let most = MOST_OF_LIBRARY;
        let rows = match section {
            LibrarySection::Playlists => {
                let query = [("sortBy", "SortName"), ("fields", PLAYLIST_FIELDS)];
                self.all(&session, items::PLAYLIST, &query, most).await
            }
            LibrarySection::Tracks => self.all(&session, items::TRACK, &NEWEST_FIRST, most).await,
            LibrarySection::Albums => self.all(&session, items::ALBUM, &NEWEST_FIRST, most).await,
            LibrarySection::Artists => {
                let wanted = Wanted {
                    path: &["Artists", "AlbumArtists"],
                    query: &[("sortBy", "SortName")],
                    most,
                };
                self.list(&session, wanted, "the artists").await
            }
            LibrarySection::Liked => self.all(&session, items::TRACK, &FAVOURITES, most).await,
            LibrarySection::History => {
                self.all(&session, items::TRACK, &LAST_PLAYED_FIRST, PAGE)
                    .await
            }
            LibrarySection::Podcasts => Err(ProviderError::Unsupported(Capability::Podcasts)),
            LibrarySection::Uploads => Err(ProviderError::Unsupported(Capability::Uploads)),
        }?;
        Ok(self.reader(&session).items(&rows))
    }

    /// Favourites and Jellyfin's thumbs-down are two marks that know
    /// nothing of each other, so setting one takes the other back. The
    /// thumbs-down shares its place with a personal rating out of ten,
    /// which another client may have set: it is only cleared when it is a
    /// thumbs-down.
    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        let what = track.to_string();
        let user = [("userId", session.user_id.as_str())];
        let favourite = ["UserFavoriteItems", raw];
        let ask = if status == LikeStatus::Liked {
            Ask::post(&favourite)
        } else {
            Ask::delete(&favourite)
        };
        let now: UserData = self.ask(&session, ask.with(&user), &what).await?.json()?;
        let rating = ["UserItems", raw, "Rating"];
        if status == LikeStatus::Disliked {
            let down = [user[0], ("likes", "false")];
            self.ask(&session, Ask::post(&rating).with(&down), &what)
                .await?;
        } else if now.likes == Some(false) {
            self.ask(&session, Ask::delete(&rating).with(&user), &what)
                .await?;
        }
        Ok(())
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        // Who is asking matters before what for: an id nobody signed in
        // could have been given is not worth a different answer.
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        for some in self.raws(tracks)?.chunks(IDS_AT_A_TIME) {
            let query = [("ids", some.join(",")), ("userId", session.user_id.clone())];
            let query = query
                .each_ref()
                .map(|(name, value)| (*name, value.as_str()));
            self.ask(
                &session,
                Ask::post(&["Playlists", raw, "Items"]).with(&query),
                &playlist.to_string(),
            )
            .await?;
        }
        Ok(())
    }

    /// The server removes places on a playlist, not tracks, so the
    /// playlist is read to find where the tracks are. A track that is on
    /// it twice goes from both.
    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        self.raws(tracks)?;
        let what = playlist.to_string();
        let reader = self.reader(&session);
        let mut places: Vec<String> = self
            .playlist_rows(&session, raw, &what)
            .await?
            .into_iter()
            .filter(|row| {
                reader
                    .track(row)
                    .is_some_and(|track| tracks.contains(&track.id))
            })
            .filter_map(|row| row.playlist_item_id)
            .collect();
        places.sort_unstable();
        places.dedup();
        for some in places.chunks(IDS_AT_A_TIME) {
            self.ask(
                &session,
                Ask::delete(&["Playlists", raw, "Items"]).with(&[("entryIds", &some.join(","))]),
                &what,
            )
            .await?;
        }
        Ok(())
    }

    /// Jellyfin lets only administrators write what a playlist says about
    /// itself, so a description is left out. It also has nothing between
    /// a playlist for its owner and one every user of the server sees; an
    /// unlisted one is made for its owner.
    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        let session = self.session().await?;
        let title = title_of(&new.title)?;
        let tracks = self.raws(&new.tracks)?;
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Made {
            id: String,
        }
        let made: Made = self
            .ask(
                &session,
                // Whether it is public is always said: some versions of
                // the server take silence for yes.
                Ask::post(&["Playlists"]).sending(json!({
                    "Name": title,
                    "Ids": tracks,
                    "UserId": session.user_id,
                    "MediaType": "Audio",
                    "Users": [],
                    "IsPublic": new.privacy == PlaylistPrivacy::Public,
                })),
                "the playlists",
            )
            .await?
            .json()?;
        let id = items::item_id(&made.id)
            .and_then(|id| PlaylistId::new(self.id.clone(), id).ok())
            .ok_or_else(|| ProviderError::Incompatible("the new playlist has no id".into()))?;
        Ok(Playlist {
            id,
            title: title.to_owned(),
            owner: None,
            track_count: u32::try_from(tracks.len()).ok(),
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
        // Refused before anything is sent, so that half of it is not done.
        if description.is_some() {
            return Err(ProviderError::Other(
                "Jellyfin does not let a playlist's description be changed from here.".into(),
            ));
        }
        let Some(title) = title.map(title_of).transpose()? else {
            return Ok(());
        };
        self.ask(
            &session,
            Ask::post(&["Playlists", raw]).sending(json!({ "Name": title })),
            &playlist.to_string(),
        )
        .await?;
        Ok(())
    }

    /// Jellyfin has no request for deleting a playlist, only one for
    /// deleting an item **and its files from the server's disk**. Given
    /// the id of an album it would delete the album's music. So the server
    /// is first asked what the id is, and nothing but a playlist this user
    /// may edit is deleted.
    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(playlist.provider(), playlist.raw())?;
        let what = playlist.to_string();
        let row = self.row(&session, raw, &what).await?;
        let same = self
            .reader(&session)
            .playlist(&row)
            .is_some_and(|found| &found.id == playlist);
        if !same {
            return Err(ProviderError::NotFound(what));
        }
        if !self.may_edit(&session, raw).await? {
            return Err(not_allowed());
        }
        self.ask(&session, Ask::delete(&["Items", raw]), &what)
            .await?;
        Ok(())
    }

    /// Says that playback began, which is when the server counts a play
    /// and puts the track in the history. It is not told of pauses or of
    /// the end; its page of what is playing lets go by itself after some
    /// minutes of hearing nothing.
    async fn report_played(&self, track: &TrackId) -> Result<()> {
        let session = self.session().await?;
        let raw = self.raw(track.provider(), track.raw())?;
        self.ask(
            &session,
            Ask::post(&["Sessions", "Playing"]).sending(json!({
                "ItemId": raw,
                "PositionTicks": 0,
                "CanSeek": true,
                "PlayMethod": "DirectPlay",
            })),
            &track.to_string(),
        )
        .await?;
        Ok(())
    }

    async fn lyrics(&self, track: &TrackId) -> Result<Option<Lyrics>> {
        let raw = self.raw(track.provider(), track.raw())?;
        let session = self.session().await?;
        let reply = self
            .send(&session, Ask::get(&["Audio", raw, "Lyrics"]))
            .await?;
        // The same answer for a track without lyrics and for no track.
        if reply.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !reply.status.is_success() {
            return Err(failure(reply.status, "the lyrics"));
        }
        Ok(reply.json::<items::LyricSheet>()?.read())
    }

    /// The server's instant mix, which begins with the track it was made
    /// from.
    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        let raw = self.raw(seed.provider(), seed.raw())?;
        let session = self.session().await?;
        let limit = RADIO.to_string();
        let query = [("userId", session.user_id.as_str()), ("limit", &limit)];
        let mix: Listed = self
            .ask(
                &session,
                Ask::get(&["Items", raw, "InstantMix"]).with(&query),
                &seed.to_string(),
            )
            .await?
            .json()?;
        let mut tracks = self.reader(&session).tracks(&items::rows(mix.items));
        tracks.retain(|track| &track.id != seed);
        Ok(tracks)
    }
}

const NEWEST_FIRST: [(&str, &str); 2] = [
    ("sortBy", "DateCreated,SortName"),
    ("sortOrder", "Descending,Ascending"),
];

const LAST_PLAYED_FIRST: [(&str, &str); 3] = [
    ("filters", "IsPlayed"),
    ("sortBy", "DatePlayed"),
    ("sortOrder", "Descending"),
];

const FAVOURITES: [(&str, &str); 2] = [("isFavorite", "true"), ("sortBy", "SortName")];

/// What a list of playlists only says when asked.
const PLAYLIST_FIELDS: &str = "ChildCount,CanDelete";
