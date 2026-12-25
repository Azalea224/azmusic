// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tidal: its catalogue through its developer platform, its songs through
//! its own web player.
//!
//! Tidal is a subscription streaming service. It publishes an API for
//! other applications (`openapi.tidal.com/v2`, described at
//! `developer.tidal.com`), and this provider speaks only that: search,
//! album, artist and playlist pages, the user's collection, likes and
//! playlist edits. The songs play in TIDAL Hi-Fi, a separate program.
//! Decision record 12 says why.
//!
//! # The application id
//!
//! Every request is made in the name of an application registered on
//! Tidal's developer dashboard. This crate has none built in and takes
//! none from anywhere else: the user registers one and names it in the
//! settings ([`Provider::application`], [`TidalProvider::set_client_id`]),
//! or whoever builds azmusic hands theirs to [`TidalProvider::new`].
//! Without one the provider says so ([`Provider::requirements`], and the
//! error of every call) and asks the network nothing. The application's
//! secret is optional ([`TidalProvider::with_client_secret`]): with it the
//! catalogue can be read while nobody is signed in, through the
//! application's own token; without it everything needs a sign-in.
//!
//! # Signing in
//!
//! By a page in the user's web browser ([`SignInMethod::Link`]): the
//! authorization code flow with a proof key, the only one the platform
//! documents for a user. [`Provider::sign_in_link`] starts listening on
//! `127.0.0.1` for the browser coming back and gives the page to open;
//! signing in with [`Credentials::Link`] waits for it, checks the `state`
//! it carries, and exchanges the code for an access token and a refresh
//! token. Both are kept through the [`SecretStore`] and nowhere else. The
//! access token is renewed shortly before it runs out and when Tidal
//! answers 401; a refresh Tidal refuses is [`ProviderError::AuthExpired`].
//!
//! # Playing
//!
//! An application like this one is given previews of up to thirty seconds,
//! and Tidal's Developer Terms (version 3.0) allow playback only "through
//! TIDAL's SDKs, namely an official, unmodified version of the TIDAL
//! Player module", which exists for the web, Android and iOS. So the
//! songs are left to that player, in a program the user installs: with
//! [`TidalProvider::with_player`], [`Provider::playback`] gives a session
//! that tells TIDAL Hi-Fi what to play (`hifi.rs`). Nothing here touches
//! the audio.
//!
//! The API does describe a way to ask for a track's stream
//! (`/trackManifests/{id}`, scope `playback`), open to an application of
//! any tier, whose answer says whether it is the whole track or a preview
//! and whether it is copy-protected. [`TidalProvider::with_playback`] is
//! for an application Tidal has allowed more, and azmusic does not use it:
//! it asks there, and plays only an answer that is the whole track with no
//! copy protection. A preview, a protected stream and a refusal are all
//! [`ProviderError::Unplayable`], which is also the answer of a provider
//! that was given neither way to play. Nothing here gets around copy
//! protection, and nothing ever will.
//!
//! # Saving
//!
//! A song is saved as a file by streamrip, another program the user
//! installs, with a Tidal sign-in of its own ([`Provider::save`],
//! `streamrip.rs`). It is told a track's number, a folder and a quality,
//! and nothing about the account or the application. It does not need
//! TIDAL Hi-Fi, and is no requirement: saving is offered only while
//! streamrip is installed ([`Capability::Saving`] comes and goes with
//! it), and someone who only listens is told nothing about it.
//!
//! # What has never met the real thing
//!
//! All of it. This was written from Tidal's published documentation and
//! API description (the version of 22 December 2026) and from the source
//! of TIDAL Hi-Fi (9.1.0) and streamrip (2.2.0), without an account, an application id or a
//! single request to Tidal. Every answer the tests read comes from
//! stand-ins on `127.0.0.1` that were written from the same sources, with
//! made-up music and people. Expect the first run against Tidal to find
//! things the description does not say: above all how lists of values are
//! written in a query, how many relationships one request may include, and
//! whether TIDAL Hi-Fi finds the button it presses on the page of today.

mod doc;
mod hifi;
mod http;
mod oauth;
mod pages;
mod streamrip;
mod tokens;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, LikeStatus, Page, Playlist, PlaylistId, ProviderId,
    SearchQuery, SearchResults, Track, TrackId,
};
use azmusic_provider::{
    Account, Application, AuthState, Capabilities, Capability, Credentials, LibrarySection,
    LinkSignIn, LinkTarget, NewPlaylist, Playback, Provider, ProviderError, Requirement,
    RequirementState, ResolveOptions, Result, SaveTarget, SavedFile, SecretStore, SignInMethod,
};
use serde_json::Value;
use tokio::sync::{MutexGuard, watch};

use hifi::Hifi;
pub use hifi::{PLAYER_ADDRESS, PlayerPlaces};
pub use oauth::Redirect;
use oauth::{Pending, Redirected};
use streamrip::Streamrip;
use tokens::{Denied, Kept};

/// The provider's id, which prefixes every id it produces and names its
/// sign-in in the secret store.
pub const PROVIDER_ID: &str = "tidal";

/// What every call says when azmusic was built without an application id.
const NO_APPLICATION: &str = "this azmusic has no Tidal application id, so it cannot use Tidal: \
     the settings, under Music sources, say how to get one";

/// Where an application is registered with Tidal.
const DASHBOARD: &str = "https://developer.tidal.com/dashboard";

/// What a sign-in asks the user to allow. `playback` is added only for
/// an application that asks for streams ([`TidalProvider::with_playback`]):
/// Tidal asks that an application request no more than it needs.
const SCOPES: [&str; 6] = [
    "user.read",
    "collection.read",
    "collection.write",
    "playlists.read",
    "playlists.write",
    "search.read",
];

/// How long the user has to finish signing in in their browser.
const SIGN_IN_TIME: Duration = Duration::from_secs(5 * 60);

/// The most one answer from the API may weigh.
const MOST_ANSWER: usize = 8 * 1024 * 1024;

/// Where Tidal is. The defaults are Tidal's own; a test points them at a
/// stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The API, without a slash at the end.
    pub api: String,
    /// The page a user signs in on.
    pub authorize: String,
    /// Where a code or a refresh token is exchanged for an access token.
    pub token: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            api: "https://openapi.tidal.com/v2".to_owned(),
            authorize: "https://login.tidal.com/authorize".to_owned(),
            token: "https://auth.tidal.com/v1/oauth2/token".to_owned(),
        }
    }
}

/// Who is signed in, as far as this run knows.
#[derive(Debug)]
enum Signed {
    /// The secret store has not been looked in yet.
    Unread,
    /// Nobody.
    Out,
    /// Someone, with their tokens.
    In(Kept),
    /// Someone was, and Tidal no longer takes their tokens.
    Expired,
}

/// How tracks are played, if at all.
#[derive(Debug, Clone)]
enum Plays {
    /// Not at all, and it says so.
    Nothing,
    /// By TIDAL Hi-Fi, which is told what to play.
    InHifi(Hifi),
    /// By azmusic's own engine, from the streams Tidal gives this
    /// application.
    Streams,
}

/// Whose token a request is made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// The signed-in user's, and failing that the application's own:
    /// for the catalogue, which is the same for everyone.
    Anyone,
    /// The signed-in user's only: for what is theirs.
    Account,
}

/// A token to make one request with.
struct Token {
    value: String,
    /// Whether it is a user's, not the application's own.
    of_user: bool,
    /// The country to ask the catalogue as.
    country: Option<String>,
}

/// What Tidal said when it refused a request.
#[derive(Debug)]
pub(crate) struct Said {
    pub(crate) status: u16,
    /// Its code for why, such as `GEO_RESTRICTED`.
    pub(crate) code: Option<String>,
    /// Its sentence for why.
    detail: Option<String>,
}

/// Tidal.
pub struct TidalProvider {
    id: ProviderId,
    /// The id of the application azmusic came with, if it came with one.
    built_in: Option<String>,
    /// The id of the application requests are made in the name of. Only
    /// changed with the lock on `signed` held, so that a sign-in and the
    /// application it was given to are read together.
    client_id: RwLock<Option<String>>,
    client_secret: Option<String>,
    redirect: Redirect,
    plays: Plays,
    saves: Streamrip,
    country: Option<String>,
    endpoints: Endpoints,
    sign_in_time: Duration,
    secrets: Arc<dyn SecretStore>,
    http: Option<reqwest::Client>,
    signed: tokio::sync::Mutex<Signed>,
    /// The application's own token and when it runs out. Never kept
    /// between runs: it costs one request to get another.
    own_token: tokio::sync::Mutex<Option<(String, u64)>>,
    /// The sign-in that has begun and that nobody is waiting on yet.
    pending: Mutex<Option<Pending>>,
    /// Counts the sign-ins begun, so that one being waited on hears of
    /// the next.
    begun: watch::Sender<u64>,
}

impl std::fmt::Debug for TidalProvider {
    /// Never prints the application's secret or a token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TidalProvider")
            .field("has_client_id", &self.client_id().is_ok())
            .field("has_client_secret", &self.client_secret.is_some())
            .field("redirect", &self.redirect)
            .field("plays", &self.plays)
            .field("endpoints", &self.endpoints)
            .finish_non_exhaustive()
    }
}

/// Text from a setting, or nothing when it is blank.
fn given(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

impl TidalProvider {
    /// A provider for the application `client_id` names, the one azmusic
    /// comes with, which keeps its sign-in in `secrets`. With `None` it
    /// can do nothing, and says so, until it is given the id of another
    /// ([`Self::set_client_id`]).
    pub fn new(client_id: Option<String>, secrets: Arc<dyn SecretStore>) -> Self {
        let built_in = given(client_id);
        Self {
            id: ProviderId::new(PROVIDER_ID).expect("static id is valid"),
            client_id: RwLock::new(built_in.clone()),
            built_in,
            client_secret: None,
            redirect: Redirect::default(),
            plays: Plays::Nothing,
            saves: Streamrip::of_this_desktop(),
            country: None,
            endpoints: Endpoints::default(),
            sign_in_time: SIGN_IN_TIME,
            secrets,
            http: http::client(),
            signed: tokio::sync::Mutex::new(Signed::Unread),
            own_token: tokio::sync::Mutex::new(None),
            pending: Mutex::new(None),
            begun: watch::Sender::new(0),
        }
    }

    /// The application's secret, with which the catalogue can be read
    /// while nobody is signed in. It is the builder's own, from Tidal's
    /// dashboard, like the id.
    #[must_use]
    pub fn with_client_secret(mut self, secret: Option<String>) -> Self {
        self.client_secret = given(secret);
        self
    }

    /// The address Tidal sends the browser back to, as it is registered
    /// for the application.
    #[must_use]
    pub fn with_redirect(mut self, redirect: Redirect) -> Self {
        self.redirect = redirect;
        self
    }

    /// Has tracks played by TIDAL Hi-Fi, which answers at `address`:
    /// [`PLAYER_ADDRESS`] unless the user gave it another. When it does
    /// not it is started, if it is in one of `places`. See the crate's own
    /// words on playing.
    #[must_use]
    pub fn with_player(mut self, address: &str, places: PlayerPlaces) -> Self {
        self.plays = Plays::InHifi(Hifi::new(address, places));
        self
    }

    /// Lets the provider ask Tidal for streams, for azmusic's own engine
    /// to play. Off by default, and in place of [`Self::with_player`]: see
    /// the crate's own words on playing. Only for an application Tidal has
    /// allowed to play outside its own player.
    #[must_use]
    pub fn with_playback(mut self, allowed: bool) -> Self {
        self.plays = if allowed {
            Plays::Streams
        } else {
            Plays::Nothing
        };
        self
    }

    /// The country to ask the catalogue as while nobody is signed in, as
    /// two letters (`NO`, `US`). A signed-in account's own country is
    /// used in its place.
    #[must_use]
    pub fn with_country(mut self, country: Option<String>) -> Self {
        self.country = given(country)
            .map(|country| country.to_ascii_uppercase())
            .filter(|country| {
                country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase())
            });
        self
    }

    /// Other addresses than Tidal's own, for a test.
    #[must_use]
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    /// How long a sign-in waits for the browser.
    #[must_use]
    pub fn with_sign_in_time(mut self, time: Duration) -> Self {
        self.sign_in_time = time;
        self
    }

    /// What a sign-in asks the user to allow.
    fn scopes(&self) -> Vec<&'static str> {
        let streams = matches!(self.plays, Plays::Streams).then_some("playback");
        SCOPES.into_iter().chain(streams).collect()
    }

    /// Makes requests in the name of the application the user registered,
    /// or with `None` (or a blank) of the one azmusic came with. Says
    /// whether that is another one than before.
    ///
    /// Tidal gives a sign-in to one application, and no other can use
    /// it. So the sign-in of the application before is left where it is
    /// kept, in case the user goes back to it, and nobody is signed in
    /// until the new application has one of its own.
    pub async fn set_client_id(&self, id: Option<String>) -> bool {
        let wanted = given(id).or_else(|| self.built_in.clone());
        let mut signed = self.signed.lock().await;
        {
            let mut current = self
                .client_id
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *current == wanted {
                return false;
            }
            *current = wanted;
        }
        // A sign-in begun in the name of the one before cannot be
        // finished in the name of this one.
        *self.pending() = None;
        self.begun.send_modify(|count| *count += 1);
        *signed = Signed::Unread;
        drop(signed);
        *self.own_token.lock().await = None;
        true
    }

    fn client_id(&self) -> Result<String> {
        self.client_id
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| ProviderError::Other(NO_APPLICATION.to_owned()))
    }

    fn http(&self) -> Result<&reqwest::Client> {
        self.http.as_ref().ok_or_else(|| {
            ProviderError::Network("this computer's TLS could not be set up".to_owned())
        })
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether an id is one of this provider's and fit for an address.
    fn is_mine(&self, provider: &ProviderId, raw: &str) -> bool {
        provider == &self.id && doc::is_id(raw)
    }

    /// Who is signed in, looking in the secret store the first time. With
    /// no application id nothing is looked for: a kept sign-in could not
    /// be renewed. Nor could one that was given to another application,
    /// which counts as none.
    async fn signed(&self) -> MutexGuard<'_, Signed> {
        let mut signed = self.signed.lock().await;
        if matches!(*signed, Signed::Unread) {
            *signed = Signed::Out;
            if let Ok(client_id) = self.client_id() {
                match self.secrets.load(PROVIDER_ID).await {
                    Ok(Some(kept)) => match serde_json::from_str::<Kept>(&kept) {
                        Ok(kept) if kept.client_id == client_id => *signed = Signed::In(kept),
                        Ok(_) => tracing::info!(
                            "the kept Tidal sign-in is another application's, and is not used"
                        ),
                        Err(_) => tracing::warn!("the kept Tidal sign-in could not be read"),
                    },
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "could not look for a kept Tidal sign-in"),
                }
            }
        }
        signed
    }

    /// Writes the sign-in to the secret store.
    async fn keep(&self, kept: &Kept) {
        let Ok(text) = serde_json::to_string(kept) else {
            return;
        };
        if let Err(error) = self.secrets.save(PROVIDER_ID, &text).await {
            // Signed in all the same, until azmusic closes.
            tracing::warn!(%error, "the Tidal sign-in could not be kept for next time");
        }
    }

    /// Exchanges the refresh token for a new access token. The lock on
    /// who is signed in is held meanwhile, so two requests that find the
    /// token stale renew it once.
    async fn refresh(&self, signed: &mut Signed) -> Result<()> {
        let Signed::In(kept) = signed else {
            return Err(ProviderError::AuthRequired);
        };
        let Some(refresh_token) = kept.refresh_token.clone() else {
            *signed = Signed::Expired;
            return Err(ProviderError::AuthExpired);
        };
        // The documentation's example sends the two first fields alone.
        // The client id is added because OAuth lets a server ask it of an
        // application with no secret, and an extra field does no harm.
        let client_id = self.client_id()?;
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", client_id.as_str()),
        ];
        match tokens::ask(self.http()?, &self.endpoints.token, &form, None).await {
            Ok(granted) => {
                kept.renew(granted);
                let kept = kept.clone();
                self.keep(&kept).await;
                Ok(())
            }
            Err(Denied::Refused(why)) => {
                tracing::debug!(why, "Tidal refused to renew the sign-in");
                *signed = Signed::Expired;
                Err(ProviderError::AuthExpired)
            }
            Err(Denied::Failed(error)) => Err(error),
        }
    }

    /// The application's own token, asked for when there is none or it
    /// is about to run out.
    async fn own_token(&self) -> Result<String> {
        let Some(secret) = self.client_secret.as_deref() else {
            return Err(ProviderError::AuthRequired);
        };
        let mut own = self.own_token.lock().await;
        if let Some((token, expires_at)) = &*own
            && *expires_at > tokens::now().saturating_add(60)
        {
            return Ok(token.clone());
        }
        let form = [("grant_type", "client_credentials")];
        let client_id = self.client_id()?;
        let basic = Some((client_id.as_str(), secret));
        match tokens::ask(self.http()?, &self.endpoints.token, &form, basic).await {
            Ok(granted) => {
                *own = Some((
                    granted.access_token.clone(),
                    tokens::expiry(granted.expires_in),
                ));
                Ok(granted.access_token)
            }
            Err(Denied::Refused(why)) => Err(ProviderError::Other(format!(
                "Tidal did not accept this azmusic's application id and secret ({why})"
            ))),
            Err(Denied::Failed(error)) => Err(error),
        }
    }

    /// The token to make a request with.
    async fn token(&self, who: Who) -> Result<Token> {
        self.client_id()?;
        {
            let mut signed = self.signed().await;
            if matches!(&*signed, Signed::In(kept) if kept.is_stale()) {
                self.refresh(&mut signed).await?;
            }
            match &*signed {
                Signed::In(kept) => {
                    return Ok(Token {
                        value: kept.access_token.clone(),
                        of_user: true,
                        country: kept.country.clone(),
                    });
                }
                Signed::Expired => return Err(ProviderError::AuthExpired),
                Signed::Out | Signed::Unread => {}
            }
        }
        if who == Who::Account {
            return Err(ProviderError::AuthRequired);
        }
        Ok(Token {
            value: self.own_token().await?,
            of_user: false,
            country: self.country.clone(),
        })
    }

    /// After Tidal answered 401 to `token`: gets another, unless someone
    /// else already has.
    async fn renew_after_refusal(&self, token: &Token) -> Result<()> {
        if token.of_user {
            let mut signed = self.signed().await;
            if matches!(&*signed, Signed::In(kept) if kept.access_token == token.value) {
                self.refresh(&mut signed).await?;
            }
        } else {
            let mut own = self.own_token.lock().await;
            if matches!(&*own, Some((value, _)) if *value == token.value) {
                *own = None;
            }
        }
        Ok(())
    }

    /// One request with `token`, and what came back: the status and the
    /// body. `path` is made of fixed words and checked ids only.
    async fn once(
        &self,
        token: &Token,
        method: &reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        with_country: bool,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>)> {
        let api = self.endpoints.api.trim_end_matches('/');
        let mut url = url::Url::parse(&format!("{api}{path}")).map_err(|_| {
            ProviderError::Other("the address of Tidal's API is not one".to_owned())
        })?;
        let mut query = query.to_vec();
        if let Some(country) = token.country.as_deref().filter(|_| with_country) {
            query.push(("countryCode", country));
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut request = self
            .http()?
            .request(method.clone(), url)
            .bearer_auth(&token.value)
            .header(reqwest::header::ACCEPT, "application/vnd.api+json");
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/vnd.api+json")
                .body(body.to_string());
        }
        let response = request
            .send()
            .await
            .map_err(|error| http::unreachable(&error))?;
        let status = response.status().as_u16();
        Ok((status, http::read(response, MOST_ANSWER).await?))
    }

    /// Asks the API, renewing the token once if Tidal no longer takes
    /// it. `Ok(Err(..))` is Tidal saying no in a way the caller may want
    /// to put into its own words.
    pub(crate) async fn ask(
        &self,
        who: Who,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Result<Value, Said>> {
        // The catalogue is asked as a country; what is the user's own
        // is not.
        let with_country = who == Who::Anyone;
        let mut token = self.token(who).await?;
        let mut answer = self
            .once(&token, &method, path, query, with_country, body)
            .await?;
        if answer.0 == 401 {
            self.renew_after_refusal(&token).await?;
            token = self.token(who).await?;
            answer = self
                .once(&token, &method, path, query, with_country, body)
                .await?;
        }
        let (status, body) = answer;
        match status {
            200..=299 => {
                if body.iter().all(u8::is_ascii_whitespace) {
                    return Ok(Ok(Value::Null));
                }
                serde_json::from_slice(&body).map(Ok).map_err(|_| {
                    ProviderError::Incompatible("Tidal's answer could not be read".to_owned())
                })
            }
            401 if token.of_user => {
                // A token Tidal gave a moment ago and will not take.
                *self.signed().await = Signed::Expired;
                Err(ProviderError::AuthExpired)
            }
            401 => Err(ProviderError::Other(
                "Tidal does not take this azmusic's application id".to_owned(),
            )),
            429 => Err(ProviderError::RateLimited),
            500..=599 => Err(ProviderError::Network(format!(
                "Tidal answered with status {status}"
            ))),
            _ => Ok(Err(said(status, &body, &token.value))),
        }
    }

    /// [`Self::ask`], with a refusal put into general words.
    pub(crate) async fn send(
        &self,
        who: Who,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value> {
        self.ask(who, method, path, query, body)
            .await?
            .map_err(|said| said.into_error())
    }

    /// [`Self::send`] for reading.
    pub(crate) async fn get(&self, who: Who, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        self.send(who, reqwest::Method::GET, path, query, None)
            .await
    }

    /// Finishes the sign-in that [`Provider::sign_in_link`] began.
    async fn finish_sign_in(&self) -> Result<Account> {
        let client_id = self.client_id()?;
        let mut newer = self.begun.subscribe();
        let Some(mut pending) = self.pending().take() else {
            return Err(ProviderError::Other(
                "there is no Tidal sign-in to finish: begin one first".to_owned(),
            ));
        };
        let redirected = tokio::select! {
            redirected = &mut pending.redirected => redirected.ok(),
            _ = newer.changed() => {
                return Err(ProviderError::Other(
                    "this Tidal sign-in was given up before it was finished".to_owned(),
                ));
            }
            () = tokio::time::sleep_until(pending.deadline) => {
                return Err(ProviderError::Other(
                    "the Tidal sign-in was not finished in time: begin it again".to_owned(),
                ));
            }
        };
        let code = match redirected {
            Some(Redirected::Code(code)) => code,
            Some(Redirected::Refused(why)) => {
                return Err(ProviderError::Other(format!(
                    "Tidal did not sign you in ({why})"
                )));
            }
            None => {
                return Err(ProviderError::Other(
                    "the Tidal sign-in stopped listening before the browser came back".to_owned(),
                ));
            }
        };
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", client_id.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", pending.redirect_uri.as_str()),
            ("code_verifier", pending.verifier.as_str()),
        ];
        let granted = match tokens::ask(self.http()?, &self.endpoints.token, &form, None).await {
            Ok(granted) => granted,
            Err(Denied::Refused(why)) => {
                return Err(ProviderError::Other(format!(
                    "Tidal did not accept the sign-in ({why})"
                )));
            }
            Err(Denied::Failed(error)) => return Err(error),
        };
        drop(pending);

        // Who that is, asked with the new token before anything is kept.
        let token = Token {
            value: granted.access_token.clone(),
            of_user: true,
            country: None,
        };
        let (status, body) = self
            .once(&token, &reqwest::Method::GET, "/users/me", &[], false, None)
            .await?;
        if !(200..=299).contains(&status) {
            return Err(said(status, &body, &token.value).into_error());
        }
        let user: Value = serde_json::from_slice(&body).map_err(|_| {
            ProviderError::Incompatible("Tidal's answer about the account could not be read".into())
        })?;
        let Some(user_id) = user["data"]["id"].as_str() else {
            return Err(ProviderError::Incompatible(
                "Tidal's answer about the account names nobody".to_owned(),
            ));
        };
        let attributes = &user["data"]["attributes"];
        let text = |name: &str| attributes[name].as_str().unwrap_or_default().trim();
        let mut name = format!("{} {}", text("firstName"), text("lastName"))
            .trim()
            .to_owned();
        if name.is_empty() {
            name = text("username").to_owned();
        }
        if name.is_empty() {
            name = "Tidal account".to_owned();
        }
        let kept = Kept {
            access_token: granted.access_token,
            refresh_token: granted.refresh_token,
            expires_at: tokens::expiry(granted.expires_in),
            user_id: user_id.to_owned(),
            name,
            country: given(attributes["country"].as_str().map(str::to_owned)),
            client_id,
        };
        let account = account_of(&kept);
        let mut signed = self.signed().await;
        if self.client_id().ok().as_ref() != Some(&kept.client_id) {
            return Err(ProviderError::Other(
                "this Tidal sign-in was given up before it was finished".to_owned(),
            ));
        }
        self.keep(&kept).await;
        *signed = Signed::In(kept);
        Ok(account)
    }
}

/// The account as azmusic shows it. Tidal's account has no picture the
/// API gives, and whether it is a paying one is not asked.
fn account_of(kept: &Kept) -> Account {
    Account {
        name: kept.name.clone(),
        avatar_url: None,
        premium: None,
    }
}

/// Reads Tidal's refusal out of an error document. Its sentence is left
/// out if it repeats the token, which it has no reason to.
fn said(status: u16, body: &[u8], token: &str) -> Said {
    let document: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let first = &document["errors"][0];
    let tidy = |text: &str, most: usize| -> String {
        text.chars()
            .filter(|c| !c.is_control())
            .take(most)
            .collect()
    };
    Said {
        status,
        code: first["code"]
            .as_str()
            .map(|code| tidy(code, 48))
            .filter(|code| !code.is_empty()),
        detail: first["detail"]
            .as_str()
            .filter(|detail| !detail.contains(token))
            .map(|detail| tidy(detail, 160))
            .filter(|detail| !detail.is_empty()),
    }
}

impl Said {
    /// Tidal's words for it, in brackets, or nothing.
    fn words(&self) -> String {
        match (&self.code, &self.detail) {
            (Some(code), Some(detail)) => format!(" ({code}: {detail})"),
            (Some(words), None) | (None, Some(words)) => format!(" ({words})"),
            (None, None) => String::new(),
        }
    }

    /// The refusal as the error a caller with nothing more to say gives.
    pub(crate) fn into_error(self) -> ProviderError {
        let words = self.words();
        match self.status {
            404 => ProviderError::NotFound(format!("Tidal has no such thing{words}")),
            403 => ProviderError::Other(format!("Tidal would not allow that{words}")),
            400 | 409 => {
                ProviderError::Incompatible(format!("Tidal did not take the request{words}"))
            }
            status => {
                ProviderError::Incompatible(format!("Tidal answered with status {status}{words}"))
            }
        }
    }
}

#[async_trait]
impl Provider for TidalProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Tidal"
    }

    /// No home or explore page, search suggestions, lyrics, history or
    /// play reporting: the platform either keeps those to Tidal's own
    /// applications or has them in a shape that could not be written
    /// blind.
    fn capabilities(&self) -> Capabilities {
        [
            Capability::Auth,
            Capability::Search,
            Capability::Catalog,
            Capability::TrackInfo,
            Capability::Library,
            Capability::Rating,
            Capability::PlaylistEditing,
            Capability::Radio,
        ]
        .into_iter()
        .chain(matches!(self.plays, Plays::InHifi(_)).then_some(Capability::OwnPlayer))
        // Offered only where the program that saves is there.
        .chain(self.saves.installed().then_some(Capability::Saving))
        .collect()
    }

    /// `tidal.com/browse/track/1`, `tidal.com/album/2`,
    /// `listen.tidal.com/playlist/<id>` and the like.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let url = url::Url::parse(url).ok()?;
        if !matches!(url.scheme(), "https" | "http")
            || !matches!(
                url.host_str()?,
                "tidal.com" | "www.tidal.com" | "listen.tidal.com"
            )
        {
            return None;
        }
        let mut parts = url.path_segments()?.filter(|part| !part.is_empty());
        let mut kind = parts.next()?;
        if kind == "browse" {
            kind = parts.next()?;
        }
        let raw = parts.next().filter(|raw| doc::is_id(raw))?;
        let id = self.id.clone();
        match kind {
            "track" => TrackId::new(id, raw).ok().map(LinkTarget::Track),
            "album" => AlbumId::new(id, raw).ok().map(LinkTarget::Album),
            "artist" => ArtistId::new(id, raw).ok().map(LinkTarget::Artist),
            "playlist" => PlaylistId::new(id, raw).ok().map(LinkTarget::Playlist),
            _ => None,
        }
    }

    fn application(&self) -> Option<Application> {
        Some(Application {
            built_in: self.built_in.is_some(),
            page: DASHBOARD.to_owned(),
            advice: format!(
                "Tidal answers only applications registered with it. Register one of your own \
                 on its developer page, give it the redirect address {} and the scopes {}, and \
                 paste its client ID here. Never use the ID of somebody else's application.",
                self.redirect.address(),
                self.scopes().join(", ")
            ),
        })
    }

    /// The application id, when there is none: nothing works without it.
    /// And the program that plays, whether it runs or not. The one that
    /// saves is not among them: it is missed only by who saves a song.
    async fn requirements(&self) -> Vec<Requirement> {
        let mut needed = Vec::new();
        if self.client_id().is_err() {
            needed.push(Requirement {
                name: "Tidal application id".to_owned(),
                purpose: "Signs in to Tidal and reads its catalogue".to_owned(),
                state: RequirementState::Missing,
                version: None,
                location: None,
                note: None,
                advice: "Tidal gives one to whoever registers an application at \
                         developer.tidal.com. The settings, under Music sources, say how and \
                         take it."
                    .to_owned(),
            });
        }
        if let Plays::InHifi(hifi) = &self.plays {
            needed.push(hifi.requirement().await);
        }
        needed
    }

    fn track_url(&self, track: &TrackId) -> Option<String> {
        self.is_mine(track.provider(), track.raw())
            .then(|| format!("https://tidal.com/browse/track/{}", track.raw()))
    }

    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        if !self.is_mine(track.provider(), track.raw()) {
            return Err(pages::not_found("track"));
        }
        match &self.plays {
            Plays::Nothing => Err(ProviderError::Unplayable(pages::PLAYBACK_OFF.to_owned())),
            Plays::Streams => self.stream(track, options).await.map(Playback::Stream),
            // It finds a track by this number, and only by a number.
            Plays::InHifi(_) if !track.raw().bytes().all(|byte| byte.is_ascii_digit()) => {
                Err(pages::not_found("track"))
            }
            Plays::InHifi(hifi) => Ok(Playback::Session(hifi.session(track.raw(), options.length))),
        }
    }

    /// Leaves it to streamrip, whoever is signed in here and whatever
    /// plays the songs.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<SavedFile> {
        if !self.is_mine(track.id.provider(), track.id.raw()) {
            return Err(pages::not_found("track"));
        }
        self.saves.save(track.id.raw(), target, options).await
    }

    /// Who is signed in, from what is kept. A sign-in whose token has run
    /// out is renewed here, so that one Tidal no longer takes shows as
    /// expired at start-up and not at the first click.
    async fn auth_state(&self) -> AuthState {
        let mut signed = self.signed().await;
        if matches!(&*signed, Signed::In(kept) if kept.is_stale()) {
            // A failure to reach Tidal leaves the sign-in as it was.
            let _ = self.refresh(&mut signed).await;
        }
        match &*signed {
            Signed::In(kept) => AuthState::SignedIn(account_of(kept)),
            Signed::Expired => AuthState::Expired,
            Signed::Out | Signed::Unread => AuthState::SignedOut,
        }
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        match credentials {
            Credentials::Link => self.finish_sign_in().await,
            _ => Err(ProviderError::Other(
                "Tidal is signed in to on its own page, in a web browser".to_owned(),
            )),
        }
    }

    async fn sign_out(&self) -> Result<()> {
        // A sign-in still waiting for the browser is given up with it.
        *self.pending() = None;
        self.begun.send_modify(|count| *count += 1);
        *self.signed().await = Signed::Out;
        self.secrets
            .clear(PROVIDER_ID)
            .await
            .map_err(|error| ProviderError::Other(format!("signed out, but {error}")))
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Link]
    }

    async fn sign_in_link(&self) -> Result<LinkSignIn> {
        let client_id = self.client_id()?;
        // Give up on the one before first: with a fixed port the two
        // could not both listen.
        *self.pending() = None;
        self.begun.send_modify(|count| *count += 1);
        let (url, pending) = oauth::begin(oauth::Begin {
            authorize: &self.endpoints.authorize,
            client_id: &client_id,
            scopes: &self.scopes(),
            redirect: &self.redirect,
            time: self.sign_in_time,
        })
        .await?;
        *self.pending() = Some(pending);
        Ok(LinkSignIn {
            url,
            code: None,
            expires_in: self.sign_in_time,
        })
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        self.find(query).await
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        self.one_track(id).await
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        self.album_page(id).await
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        self.artist_page(id).await
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        self.playlist_page(id).await
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        self.collection(section).await
    }

    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        self.set_liked(track, status).await
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        self.add_to_playlist(playlist, tracks).await
    }

    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        self.remove_from_playlist(playlist, tracks).await
    }

    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        self.make_playlist(new).await
    }

    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        self.change_playlist(playlist, title, description).await
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        self.delete_playlist(playlist).await
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        self.similar(seed).await
    }
}
