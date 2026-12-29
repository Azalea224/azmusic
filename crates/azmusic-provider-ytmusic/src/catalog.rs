// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Catalogue calls to YouTube Music, through the `ytmapi-rs` crate.
//!
//! `ytmapi-rs` makes the requests: it knows the headers, the client version
//! and the visitor id the service expects. The replies are read here, by
//! [`parse_song_search`] and [`parse_watch_queue`], and in the `browse`
//! module, rather than by that crate's own parsers. Those
//! reject a whole reply when one result is unusual, and YouTube Music mixes
//! unusual results in often (a music video among songs has no album, for
//! one). Here a result that cannot be read is skipped and the rest are kept.
//!
//! The parsing functions are plain functions over JSON, each tested against
//! a trimmed recording of a real reply in `fixtures/`.

use std::sync::{Arc, RwLock, RwLockWriteGuard};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Comments, Episode, Item,
    LikeStatus, Lyrics, Page, Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchFilter,
    SearchResults, SearchSuggestion, Thumbnail, Track, TrackId,
};
use azmusic_provider::{
    Account, LibraryPart, LibrarySection, PlaylistPrivacy, ProviderError, Result,
};
use reqwest::header::{COOKIE, HeaderMap, HeaderValue};
use serde_json::Value;
use tokio::sync::OnceCell;
use ytmapi_rs::auth::noauth::NoAuthToken;
use ytmapi_rs::auth::{AuthToken, BrowserToken};
use ytmapi_rs::builder::YtMusicBuilder;
use ytmapi_rs::common::{AlbumID, ArtistChannelID, VideoID, YoutubeID};
use ytmapi_rs::error::ErrorKind;
use ytmapi_rs::query::search::{
    AlbumsFilter, ArtistsFilter, BasicSearch, EpisodesFilter, FilteredSearch, PlaylistsFilter,
    PodcastsFilter, SongsFilter,
};
use ytmapi_rs::query::{GetAlbumQuery, GetArtistQuery, GetWatchPlaylistQuery, Query, SearchQuery};

use crate::listing::{self, Listing, More};
use crate::request::{Ping, Post};
use crate::{browse, comments, is_page_id, is_video_id, lyrics, moods, played, podcasts};

/// The two pages of suggestions the service has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Landing {
    /// What the service suggests to this listener.
    Home,
    /// New releases and what is popular.
    Explore,
}

impl Landing {
    fn page(self) -> &'static str {
        match self {
            Self::Home => "FEmusic_home",
            Self::Explore => "FEmusic_explore",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Explore => "explore",
        }
    }
}

/// How many further parts of the home page are asked for. Each is a few
/// more shelves; the page goes on for longer than anyone scrolls.
const HOME_PARTS: usize = 2;

/// How many further parts of a part of the library are asked for as it is
/// opened, at about twenty-five items each.
const LIBRARY_PARTS: usize = 20;

/// How many are asked for each time the end of what was read comes near.
/// The web app asks for one, which the user of a fast wheel waits for.
const LIBRARY_MORE_PARTS: usize = 4;

/// How many further parts of a playlist are asked for, at about a hundred
/// tracks each. Listeners report that one holds 5,000 at the most, so this
/// is there for a reply that would go on for ever.
const PLAYLIST_PARTS: usize = 100;

/// The same for the liked songs, which are said to hold twice as many: as
/// they are opened. The rest comes a part at a time, as with the other
/// parts of the library, and nobody waits for a hundred requests.
const LIKED_PARTS: usize = 30;

/// How many further parts of a podcast's list of episodes are asked for,
/// at about twenty-five episodes each. The web app fetches the next part
/// as soon as the page is open and goes on as the listener scrolls; a
/// show can have thousands, so this stops after a hundred or so.
const PODCAST_PARTS: usize = 3;

/// How long the service gets to answer one request in full, which is what
/// the other sources give theirs. An answer takes a second or two; the rest
/// is for a slow line, on which a hundred tracks of a playlist are the most
/// to carry. A page fetched in several requests has this for each, and one
/// that runs out ends the page there, so it is waited out once at most.
const WAIT: Duration = Duration::from_secs(30);

/// Where catalogue answers come from. The provider holds one of these so
/// its tests can supply answers without the network.
#[async_trait]
pub(crate) trait CatalogSource: Send + Sync + std::fmt::Debug {
    /// Searches for songs.
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>>;

    /// The queue the service plays from a track: the track itself first,
    /// then tracks like it. `video_id` has been checked by the caller.
    async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>>;

    /// The lyrics the service has for a track, or `None` if it has none.
    /// `video_id` has been checked by the caller.
    async fn lyrics(&self, video_id: &str) -> Result<Option<Lyrics>>;

    /// Searches for everything at once (`filter` is `None`), or for albums,
    /// artists or playlists. Songs alone go through `search_songs`.
    async fn search(
        &self,
        provider: &ProviderId,
        text: &str,
        filter: Option<SearchFilter>,
    ) -> Result<SearchResults>;

    /// The searches the service offers for a partly typed one. `typed` is
    /// not blank.
    async fn suggestions(&self, typed: &str) -> Result<Vec<SearchSuggestion>>;

    /// An album and its tracks. The id has been checked by the caller, as
    /// have the ids given to `artist` and `playlist`.
    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)>;

    /// An artist and the shelves on their page.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)>;

    /// A playlist and its tracks.
    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)>;

    /// A podcast and its episodes, newest first.
    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)>;

    /// Some of what listeners wrote under a song, asked for with `token`:
    /// the one made from the song's id, or the one a reply before gave.
    /// The token has been checked by the caller.
    async fn comments(&self, token: &str) -> Result<Comments>;

    /// The home page or the explore page.
    async fn landing(&self, provider: &ProviderId, which: Landing) -> Result<Page>;

    /// One part of the signed-in user's library: how it begins, or with
    /// `more` what follows an earlier answer that gave that.
    async fn library(
        &self,
        provider: &ProviderId,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart>;

    /// The moods and genres, in the groups the service shows them in.
    async fn moods(&self, provider: &ProviderId) -> Result<Page>;

    /// The page of one mood or genre. `params` is the parameter that names
    /// it, and has been checked by the caller.
    async fn category(&self, provider: &ProviderId, params: &str) -> Result<Page>;

    /// Rates a track. Every id given to this and to the two below has
    /// been checked by the caller.
    async fn rate(&self, video_id: &str, status: LikeStatus) -> Result<()>;

    /// Adds tracks to the end of a playlist.
    async fn playlist_add(&self, playlist: &str, video_ids: &[&str]) -> Result<()>;

    /// Takes every entry for these tracks out of a playlist.
    async fn playlist_remove(&self, playlist: &str, video_ids: &[&str]) -> Result<()>;

    /// Makes a playlist and gives its id. The title and the description
    /// have been checked by the caller, as have the ids given to this and
    /// to the three below.
    async fn playlist_create(
        &self,
        title: &str,
        description: &str,
        privacy: PlaylistPrivacy,
        video_ids: &[&str],
    ) -> Result<String>;

    /// Gives a playlist another title, another description, or both.
    async fn playlist_edit(
        &self,
        playlist: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()>;

    /// Deletes a playlist.
    async fn playlist_delete(&self, playlist: &str) -> Result<()>;

    /// Tells the service the account has started playing a track: one
    /// request about the track, and one for the address its reply names.
    async fn report_played(&self, video_id: &str) -> Result<()>;

    /// Signs in with a `Cookie` header and says whose account it is.
    /// [`ProviderError::AuthExpired`] when the service does not take the
    /// cookies as signed in.
    async fn sign_in(&self, cookie_header: &str) -> Result<Account>;

    /// Goes back to asking as nobody.
    fn sign_out(&self);

    /// Who is signed in.
    fn account(&self) -> Option<Account>;

    /// Whether the service has refused the sign-in since it was made.
    fn expired(&self) -> bool;
}

/// A signed-in connection and whose it is.
struct Session {
    client: ytmapi_rs::YtMusic<BrowserToken>,
    account: Account,
}

/// Who is signed in, and whether the service has refused the sign-in that
/// was there before. The two change together.
#[derive(Default)]
struct Standing {
    session: Option<Arc<Session>>,
    expired: bool,
}

/// The connection to YouTube Music: signed out, or as an account once
/// [`CatalogSource::sign_in`] has succeeded.
///
/// A connection needs one request to set itself up, so the signed-out one
/// is made on first use and then kept. A failed attempt is not kept, so
/// the next call tries again. While an account is signed in every request
/// is made as that account, so results are the ones the account would see.
pub(crate) struct Catalog {
    anonymous: OnceCell<ytmapi_rs::YtMusic<NoAuthToken>>,
    standing: RwLock<Standing>,
    /// Where the lyrics of the songs lately asked about are.
    lyrics_pages: lyrics::Pages,
    /// How long one request may take: [`WAIT`].
    wait: Duration,
    /// A stand-in on this computer every request is sent to.
    #[cfg(test)]
    stand_in: Option<String>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            anonymous: OnceCell::new(),
            standing: RwLock::default(),
            lyrics_pages: lyrics::Pages::default(),
            wait: WAIT,
            #[cfg(test)]
            stand_in: None,
        }
    }
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("connected", &self.anonymous.initialized())
            .field("signed_in", &self.session().is_some())
            .finish()
    }
}

/// The error in a reply that is an error and nothing else. Such a reply is
/// short, so long ones are not looked through.
fn refusal(reply: &str) -> Option<ProviderError> {
    if reply.len() > 16 * 1024 {
        return None;
    }
    let reply: Value = serde_json::from_str(reply).ok()?;
    reply.get("error").map(reply_error)
}

/// What every request made signed out carries.
///
/// Without a consent cookie, YouTube sends a first visit from the EU
/// through its consent page, and the page the visitor id is read from may
/// not come back. `SOCS=CAI` is the answer "reject all".
fn signed_out_headers() -> HeaderMap {
    HeaderMap::from_iter([(COOKIE, HeaderValue::from_static("SOCS=CAI"))])
}

/// Waits for a request, for no longer than `wait`. `ytmapi-rs` sets no
/// limit of its own. One that runs out says so in these words alone.
async fn within<T>(wait: Duration, asking: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(wait, asking)
        .await
        .unwrap_or_else(|_| {
            tracing::debug!("YouTube Music took too long to answer");
            Err(ProviderError::Network(
                "YouTube Music did not answer in time".into(),
            ))
        })
}

impl Catalog {
    /// The HTTP client for a connection that sends `headers` with every
    /// request.
    fn http(&self, headers: HeaderMap) -> Result<ytmapi_rs::Client> {
        let builder = reqwest::Client::builder()
            .default_headers(headers)
            // The service's reply headers can be longer than the default
            // allows.
            .http2_max_header_list_size(64 * 1024);
        #[cfg(test)]
        let builder = match &self.stand_in {
            Some(address) => builder.proxy(reqwest::Proxy::all(address).expect("an address")),
            None => builder,
        };
        builder
            .build()
            .map(ytmapi_rs::Client::new_from_reqwest_client)
            .map_err(|_| ProviderError::Other("the network library did not start".into()))
    }

    /// Sends one request over a connection.
    async fn ask<A, Q>(&self, client: &ytmapi_rs::YtMusic<A>, query: Q) -> Result<String>
    where
        A: AuthToken + Sync,
        Q: Query<A> + Send,
    {
        within(self.wait, async {
            client
                .raw_json_query::<Q>(query)
                .await
                .map_err(provider_error)
        })
        .await
    }

    /// The connection for requests made signed out.
    ///
    /// The time limit is on the whole of it: whoever waits here for the
    /// attempt of someone else waits no longer than they would for one of
    /// their own.
    async fn anonymous(&self) -> Result<&ytmapi_rs::YtMusic<NoAuthToken>> {
        let connecting = self.anonymous.get_or_try_init(|| async {
            YtMusicBuilder::new_with_client(self.http(signed_out_headers())?)
                .build()
                .await
                .map_err(provider_error)
        });
        within(self.wait, connecting).await
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.standing
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .session
            .clone()
    }

    fn standing_mut(&self) -> RwLockWriteGuard<'_, Standing> {
        self.standing
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Signs in as a session, or out with none.
    fn set_session(&self, session: Option<Arc<Session>>) {
        *self.standing_mut() = Standing {
            session,
            expired: false,
        };
    }

    /// Sends a request, as the account when one is signed in.
    ///
    /// When the service refuses a signed-in request for want of a sign-in,
    /// the cookies have run out: the session is dropped, so the catalogue
    /// goes on working signed out, and the failure is
    /// [`ProviderError::AuthExpired`].
    async fn send<Q>(&self, query: Q) -> Result<String>
    where
        Q: Query<NoAuthToken> + Query<BrowserToken> + Send,
    {
        self.send_as(self.session().as_ref(), query).await
    }

    /// Sends a request as `session`, or signed out with none.
    async fn send_as<Q>(&self, session: Option<&Arc<Session>>, query: Q) -> Result<String>
    where
        Q: Query<NoAuthToken> + Query<BrowserToken> + Send,
    {
        let reply = match session {
            Some(session) => self.ask(&session.client, query).await,
            None => self.ask(self.anonymous().await?, query).await,
        };
        let result = reply.and_then(|reply| match refusal(&reply) {
            Some(error) => Err(error),
            None => Ok(reply),
        });
        self.settle(session, result)
    }

    /// Turns "sign in to use this" into "the sign-in ran out" when the
    /// request was made as `session`.
    fn settle<T>(&self, session: Option<&Arc<Session>>, result: Result<T>) -> Result<T> {
        match (session, result) {
            (Some(session), Err(ProviderError::AuthRequired)) => Err(self.refused(session)),
            (_, result) => result,
        }
    }

    /// What it means that the service refused `session`, which is dropped
    /// if it is still the one signed in. The answer may come after the user
    /// has signed in afresh or out, and then says nothing about that: the
    /// error is not [`ProviderError::AuthExpired`] then, which whoever
    /// asked takes to be about the account signed in now.
    fn refused(&self, session: &Arc<Session>) -> ProviderError {
        let mut standing = self.standing_mut();
        let current = |now: &Arc<Session>| Arc::ptr_eq(now, session);
        if standing.session.as_ref().is_some_and(current) {
            tracing::warn!("YouTube Music no longer accepts the saved sign-in");
            *standing = Standing {
                session: None,
                expired: true,
            };
        }
        // Also for the second of two requests refused at once.
        if standing.expired {
            ProviderError::AuthExpired
        } else {
            tracing::debug!("YouTube Music refused a sign-in that is no longer used");
            ProviderError::Other(
                "Your sign-in changed while YouTube Music was being asked. Try again.".into(),
            )
        }
    }

    /// The liked songs, which are a playlist with an id of its own: how it
    /// begins, or what follows `after`.
    async fn liked(&self, provider: &ProviderId, after: Option<More>) -> Result<LibraryPart> {
        let raw = "LM";
        let page = format!("VL{raw}");
        let ask = |next: More| self.send(more_of(&page, &next));
        let (tracks, more) = match after {
            None => {
                let id = PlaylistId::new(provider.clone(), raw)
                    .map_err(|_| ProviderError::Other("the liked songs have no id".into()))?;
                let reply = self.playlist_page(raw).await?;
                let (_, mut tracks, more) = browse::parse_playlist(provider, &id, &reply)?;
                let more = read_tracks_on(provider, &mut tracks, more, LIKED_PARTS, ask).await;
                (tracks, more)
            }
            Some(after) => tracks_after(&after, provider, &ask(after.clone()).await?)?,
        };
        Ok(LibraryPart {
            items: liked_tracks(tracks),
            more: more.as_ref().map(written),
        })
    }

    /// A page of lists and up to `parts` further parts of it, as shelves.
    /// A shelf that comes round again in a later part is kept once.
    async fn listing(
        &self,
        provider: &ProviderId,
        page: &str,
        what: &str,
        parts: usize,
    ) -> Result<Listing> {
        let session = self.session();
        let first = self.send_as(session.as_ref(), Post::browse(page)).await?;
        let first = self.settle(
            session.as_ref(),
            listing::parse_listing(provider, &first, what),
        )?;
        let ask = |next: More| self.send(more_of(page, &next));
        Ok(read_on(provider, what, first, parts, ask).await)
    }

    /// The reply to the request the web app makes when a song starts: what
    /// plays after it, and the tabs beside that. Where the song's lyrics
    /// are is noted on the way, for [`CatalogSource::lyrics`].
    async fn watch(&self, video_id: &str) -> Result<String> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(video_id));
        let reply = self.send(query).await?;
        // Only what the reply says: one whose tabs cannot be found is
        // not noted, and the song is asked about again when its lyrics
        // are wanted.
        if let Some(page) = lyrics::known_page_of(&reply) {
            self.lyrics_pages.note(video_id, page);
        }
        Ok(reply)
    }

    /// The first page of a playlist as the service sent it.
    async fn playlist_page(&self, raw_id: &str) -> Result<String> {
        // A playlist's page is asked for by the list's id with a prefix.
        self.send(Post::browse(&format!("VL{raw_id}"))).await
    }
}

/// Reads on where `listing` ends: up to so many parts more, which `ask`
/// fetches. What was read is worth more than an error, so a part that
/// cannot be had or read ends it, and is then still there to be asked for.
async fn read_on<Asking>(
    provider: &ProviderId,
    what: &str,
    mut listing: Listing,
    parts: usize,
    ask: impl Fn(More) -> Asking,
) -> Listing
where
    Asking: Future<Output = Result<String>>,
{
    for _ in 0..parts {
        let Some(next) = &listing.more else { break };
        let reply = ask(next.clone()).await;
        let part = match reply.and_then(|reply| part_after(next, provider, &reply, what)) {
            Ok(part) => part,
            Err(error) => {
                tracing::debug!(%error, "could not fetch more of the {what}");
                break;
            }
        };
        listing.more = part.more;
        for shelf in part.shelves {
            let known = listing
                .shelves
                .iter_mut()
                .find(|kept| !shelf.title.is_empty() && kept.title == shelf.title);
            match known {
                Some(kept) => {
                    for item in shelf.items {
                        if !kept.items.contains(&item) {
                            kept.items.push(item);
                        }
                    }
                }
                None => listing.shelves.push(shelf),
            }
        }
    }
    listing
}

/// Reads the part of a list that was asked for with `asked`. One with
/// nothing in it, or that leads back to itself, is where the list ends,
/// whatever it says of going on.
fn part_after(asked: &More, provider: &ProviderId, reply: &str, what: &str) -> Result<Listing> {
    let mut part = listing::parse_listing(provider, reply, what)?;
    if part.shelves.is_empty() || part.more.as_ref() == Some(asked) {
        part.more = None;
    }
    Ok(part)
}

/// The same for the tracks of a playlist, which are added to `tracks`. Says
/// how it goes on after them.
async fn read_tracks_on<Asking>(
    provider: &ProviderId,
    tracks: &mut Vec<Track>,
    mut more: Option<More>,
    parts: usize,
    ask: impl Fn(More) -> Asking,
) -> Option<More>
where
    Asking: Future<Output = Result<String>>,
{
    for _ in 0..parts {
        let Some(next) = &more else { break };
        let reply = ask(next.clone()).await;
        match reply.and_then(|reply| tracks_after(next, provider, &reply)) {
            Ok((found, after)) => {
                tracks.extend(found);
                more = after;
            }
            Err(error) => {
                tracing::debug!(%error, "could not fetch more of the playlist");
                break;
            }
        }
    }
    more
}

/// Reads the part of a playlist that was asked for with `asked`. It ends as
/// a list does in [`part_after`].
fn tracks_after(
    asked: &More,
    provider: &ProviderId,
    reply: &str,
) -> Result<(Vec<Track>, Option<More>)> {
    let (found, after) = listing::parse_more_tracks(provider, reply)?;
    let after = after.filter(|after| !found.is_empty() && after != asked);
    Ok((found, after))
}

/// How to go on in a list, as the interface keeps it, and back. It comes
/// from the service and goes back there, and nowhere else.
fn written(more: &More) -> String {
    match more {
        More::SamePage(token) => format!("page {token}"),
        More::Token(token) => format!("token {token}"),
    }
}

fn read_more(written: &str) -> Option<More> {
    match written.split_once(' ')? {
        ("page", token) => Some(More::SamePage(token.to_owned())),
        ("token", token) => Some(More::Token(token.to_owned())),
        _ => None,
    }
}

/// The request for the next part of `page`.
fn more_of(page: &str, more: &More) -> Post {
    match more {
        More::SamePage(token) => Post::browse_more(page, token),
        More::Token(token) => Post::more(token),
    }
}

#[async_trait]
impl CatalogSource for Catalog {
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>> {
        let query: SearchQuery<'_, FilteredSearch<SongsFilter>> = text.into();
        let reply = self.send(query).await?;
        parse_song_search(provider, &reply)
    }

    async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>> {
        let reply = self.watch(video_id).await?;
        parse_watch_queue(provider, &reply)
    }

    async fn lyrics(&self, video_id: &str) -> Result<Option<Lyrics>> {
        // The reply that lists what plays after a song also says where its
        // lyrics are. When the queue was asked for from this song that is
        // known already, and one request is enough.
        let page = match self.lyrics_pages.of(video_id) {
            Some(page) => page,
            None => {
                self.watch(video_id).await?;
                self.lyrics_pages.of(video_id).flatten()
            }
        };
        let Some(page) = page else {
            return Ok(None);
        };
        let reply = self.send(Post::browse(&page)).await?;
        lyrics::parse(&reply)
    }

    async fn search(
        &self,
        provider: &ProviderId,
        text: &str,
        filter: Option<SearchFilter>,
    ) -> Result<SearchResults> {
        let reply = match filter {
            None | Some(SearchFilter::Tracks) => {
                let query: SearchQuery<'_, BasicSearch> = text.into();
                self.send(query).await
            }
            Some(SearchFilter::Albums) => {
                let query: SearchQuery<'_, FilteredSearch<AlbumsFilter>> = text.into();
                self.send(query).await
            }
            Some(SearchFilter::Artists) => {
                let query: SearchQuery<'_, FilteredSearch<ArtistsFilter>> = text.into();
                self.send(query).await
            }
            Some(SearchFilter::Playlists) => {
                let query: SearchQuery<'_, FilteredSearch<PlaylistsFilter>> = text.into();
                self.send(query).await
            }
            Some(SearchFilter::Podcasts) => {
                let query: SearchQuery<'_, FilteredSearch<PodcastsFilter>> = text.into();
                self.send(query).await
            }
            Some(SearchFilter::Episodes) => {
                let query: SearchQuery<'_, FilteredSearch<EpisodesFilter>> = text.into();
                self.send(query).await
            }
        }?;
        browse::parse_search(provider, &reply)
    }

    async fn suggestions(&self, typed: &str) -> Result<Vec<SearchSuggestion>> {
        let reply = self.send(Post::suggestions(typed)).await?;
        crate::suggestions::parse_suggestions(&reply)
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let query = GetAlbumQuery::new(AlbumID::from_raw(id.raw()));
        let reply = self.send(query).await?;
        browse::parse_album(id.provider(), id, &reply)
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let query = GetArtistQuery::new(ArtistChannelID::from_raw(id.raw()));
        let reply = self.send(query).await?;
        browse::parse_artist(id.provider(), id, &reply)
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        let reply = self.playlist_page(id.raw()).await?;
        let (playlist, mut tracks, more) = browse::parse_playlist(id.provider(), id, &reply)?;
        let page = format!("VL{}", id.raw());
        let ask = |next: More| self.send(more_of(&page, &next));
        // A long playlist cut short is still a playlist.
        let more = read_tracks_on(id.provider(), &mut tracks, more, PLAYLIST_PARTS, ask).await;
        if more.is_some() {
            tracing::info!(
                tracks = tracks.len(),
                "the playlist is longer than what was read of it"
            );
        }
        Ok((playlist, tracks))
    }

    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
        let reply = self.send(Post::browse(id.raw())).await?;
        let mut page = podcasts::parse_podcast(id.provider(), id, &reply)?;
        let mut more = page.more.take();
        for _ in 0..PODCAST_PARTS {
            let Some(next) = more.take() else { break };
            // A show cut short is still a show.
            let Ok(reply) = self.send(more_of(id.raw(), &next)).await else {
                break;
            };
            let Ok((found, after)) = podcasts::parse_more_episodes(id.provider(), &page, &reply)
            else {
                break;
            };
            if found.is_empty() {
                break;
            }
            for episode in found {
                // A part that repeats what is already there would
                // otherwise list an episode twice.
                if !page
                    .episodes
                    .iter()
                    .any(|kept| kept.track.id == episode.track.id)
                {
                    page.episodes.push(episode);
                }
            }
            more = after;
        }
        if more.is_some() {
            tracing::info!(
                episodes = page.episodes.len(),
                "the podcast has more episodes than azmusic reads"
            );
        }
        Ok((page.show, page.episodes))
    }

    async fn comments(&self, token: &str) -> Result<Comments> {
        let reply = self.send(Post::comments(token)).await?;
        comments::parse_comments(&reply)
    }

    async fn landing(&self, provider: &ProviderId, which: Landing) -> Result<Page> {
        let parts = match which {
            Landing::Home => HOME_PARTS,
            Landing::Explore => 0,
        };
        let shelves = self
            .listing(provider, which.page(), which.name(), parts)
            .await?
            .shelves;
        Ok(Page {
            title: match which {
                Landing::Home => "Home".into(),
                Landing::Explore => "Explore".into(),
            },
            shelves,
        })
    }

    async fn library(
        &self,
        provider: &ProviderId,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart> {
        if self.session().is_none() {
            return Err(if self.expired() {
                ProviderError::AuthExpired
            } else {
                ProviderError::AuthRequired
            });
        }
        let gone = || ProviderError::NotFound("the rest of that part of the library".into());
        let after = match more {
            None => None,
            Some(written) => Some(read_more(written).ok_or_else(gone)?),
        };
        let Some(page) = library_page(section) else {
            return self.liked(provider, after).await;
        };
        let what = "library";
        let listing = match after {
            None => self.listing(provider, page, what, LIBRARY_PARTS).await?,
            Some(after) => {
                // The first of them is what was asked for: where it cannot
                // be had there is nothing to show for the rest.
                let reply = self.send(more_of(page, &after)).await?;
                let part = part_after(&after, provider, &reply, what)?;
                let ask = |next: More| self.send(more_of(page, &next));
                read_on(provider, what, part, LIBRARY_MORE_PARTS - 1, ask).await
            }
        };
        Ok(LibraryPart {
            more: listing.more.as_ref().map(written),
            items: listing
                .shelves
                .into_iter()
                .flat_map(|shelf| shelf.items)
                .collect(),
        })
    }

    async fn moods(&self, provider: &ProviderId) -> Result<Page> {
        let reply = self.send(Post::browse(moods::MOODS_PAGE)).await?;
        moods::parse_moods(provider, &reply)
    }

    async fn category(&self, provider: &ProviderId, params: &str) -> Result<Page> {
        let post = Post::browse_with(moods::CATEGORY_PAGE, params);
        let reply = self.send(post).await?;
        moods::parse_category(provider, &reply)
    }

    async fn rate(&self, video_id: &str, status: LikeStatus) -> Result<()> {
        rate_outcome(&self.send(Post::rate(video_id, status)).await?)
    }

    async fn playlist_add(&self, playlist: &str, video_ids: &[&str]) -> Result<()> {
        let reply = self.send(Post::playlist_add(playlist, video_ids)).await?;
        edit_outcome(&reply)
    }

    async fn playlist_remove(&self, playlist: &str, video_ids: &[&str]) -> Result<()> {
        // Taking a track out needs the id of its place in the list, which
        // only the playlist's own page gives.
        let page = format!("VL{playlist}");
        let first = self.playlist_page(playlist).await?;
        let entries =
            entries_of(&first, video_ids, |more| self.send(more_of(&page, &more))).await?;
        if entries.is_empty() {
            return Err(ProviderError::NotFound(
                "the playlist does not hold that song".into(),
            ));
        }
        let reply = self.send(Post::playlist_remove(playlist, &entries)).await?;
        edit_outcome(&reply)
    }

    async fn playlist_create(
        &self,
        title: &str,
        description: &str,
        privacy: PlaylistPrivacy,
        video_ids: &[&str],
    ) -> Result<String> {
        let post = Post::playlist_create(title, description, privacy, video_ids);
        let reply = self.send(post).await?;
        created_playlist(&reply)
    }

    async fn playlist_edit(
        &self,
        playlist: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let post = Post::playlist_edit(playlist, title, description);
        let reply = self.send(post).await?;
        edit_outcome(&reply)
    }

    async fn playlist_delete(&self, playlist: &str) -> Result<()> {
        let reply = self.send(Post::playlist_delete(playlist)).await?;
        edit_outcome(&reply)
    }

    async fn report_played(&self, video_id: &str) -> Result<()> {
        // Only ever as an account: a play is reported to somebody's
        // history, and the address to report it at is theirs.
        let Some(session) = self.session() else {
            return Err(if self.expired() {
                ProviderError::AuthExpired
            } else {
                ProviderError::AuthRequired
            });
        };
        let asked = played::signature_timestamp(std::time::SystemTime::now());
        let reply = self
            .ask(&session.client, Post::player(video_id, asked))
            .await
            .and_then(|reply| match refusal(&reply) {
                Some(error) => Err(error),
                None => Ok(reply),
            });
        let reply = self.settle(Some(&session), reply)?;
        let ping = played::tracking_address(&reply)?.ping(&played::playback_nonce());
        // Whatever goes wrong is told in these words alone, and not
        // through `ask`, which logs the error the request itself gives:
        // that names the address, which says whose play of what this is.
        within(self.wait, async {
            session
                .client
                .raw_json_query::<Ping>(ping)
                .await
                .map(|_| ())
                .map_err(|_| {
                    ProviderError::Network("YouTube Music could not be told what was played".into())
                })
        })
        .await
    }

    async fn sign_in(&self, cookie_header: &str) -> Result<Account> {
        let connecting = YtMusicBuilder::new_with_client(self.http(HeaderMap::new())?)
            .with_browser_token_cookie(cookie_header.to_owned())
            .build();
        let client = within(self.wait, async {
            connecting.await.map_err(provider_error)
        })
        .await?;
        // Which way the service says no is worth knowing when a sign-in
        // that used to work stops: it is all there is to go on, since the
        // cookies themselves are never logged.
        let reply = self
            .ask(&client, Post::account())
            .await
            .inspect_err(|error| {
                if matches!(error, ProviderError::AuthRequired) {
                    tracing::info!("the service refused the cookies outright (401)");
                }
            })?;
        let account = listing::parse_account(&reply)
            .map_err(|error| match error {
                ProviderError::AuthRequired => ProviderError::AuthExpired,
                other => other,
            })?
            .ok_or_else(|| {
                tracing::info!("the service answered the cookies as if nobody were signed in");
                ProviderError::AuthExpired
            })?;
        self.set_session(Some(Arc::new(Session {
            client,
            account: account.clone(),
        })));
        Ok(account)
    }

    fn sign_out(&self) {
        self.set_session(None);
    }

    fn account(&self) -> Option<Account> {
        self.session().map(|session| session.account.clone())
    }

    fn expired(&self) -> bool {
        self.standing
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .expired
    }
}

/// The page a part of the library is asked for as. `None` for the liked
/// songs, which are a playlist and not a page of lists.
fn library_page(section: LibrarySection) -> Option<&'static str> {
    Some(match section {
        LibrarySection::Playlists => "FEmusic_liked_playlists",
        LibrarySection::Tracks => "FEmusic_liked_videos",
        LibrarySection::Albums => "FEmusic_liked_albums",
        LibrarySection::Artists => "FEmusic_library_corpus_artists",
        LibrarySection::History => "FEmusic_history",
        // The shows the listener saved. The page also lists the
        // service's own lists of episodes, which are playlists.
        LibrarySection::Podcasts => "FEmusic_library_non_music_audio_list",
        // The songs the listener uploaded. Their albums and artists
        // have pages of their own that azmusic does not read.
        LibrarySection::Uploads => "FEmusic_library_privately_owned_tracks",
        LibrarySection::Liked => return None,
    })
}

/// Whether a rating was taken. The service answers one with nothing that
/// says so, but what it answers is JSON; a page in its place, as when it
/// turns somebody away, comes without its status from `ytmapi-rs`.
fn rate_outcome(reply: &str) -> Result<()> {
    serde_json::from_str::<Value>(reply)
        .map(|_| ())
        .map_err(|_| ProviderError::Incompatible("the reply to a rating was not JSON".into()))
}

/// Every place a playlist has these songs at, each with the song's id:
/// from the playlist's page and the parts that follow it, which `ask`
/// fetches.
async fn entries_of<Asking>(
    first: &str,
    video_ids: &[&str],
    ask: impl Fn(More) -> Asking,
) -> Result<Vec<(String, String)>>
where
    Asking: Future<Output = Result<String>>,
{
    let read = |reply: &str| {
        serde_json::from_str::<Value>(reply)
            .map_err(|_| ProviderError::Incompatible("the playlist's page was not JSON".into()))
    };
    let first = read(first)?;
    let mut entries = listing::playlist_entries(&first);
    let mut more = browse::more_tracks_of(&first);
    // As far as a playlist is shown.
    for _ in 0..PLAYLIST_PARTS {
        let Some(next) = more.take() else { break };
        // A later part is laid out unlike the page.
        let part = read(&ask(next).await?)?;
        entries.extend(listing::playlist_entries(&part));
        more = listing::more_in(&part);
    }
    entries.retain(|(video_id, _)| video_ids.contains(&video_id.as_str()));
    Ok(entries)
}

/// Whether the service says a playlist edit was made.
fn edit_outcome(reply: &str) -> Result<()> {
    let reply: Value = serde_json::from_str(reply).map_err(|_| {
        ProviderError::Incompatible("the reply to a playlist edit was not JSON".into())
    })?;
    match reply.get("status").and_then(Value::as_str) {
        Some("STATUS_SUCCEEDED") | None => Ok(()),
        Some(_) => Err(ProviderError::Other(
            "YouTube Music did not make the change to the playlist".into(),
        )),
    }
}

/// The id of the playlist the service says it has made.
fn created_playlist(reply: &str) -> Result<String> {
    let reply: Value = serde_json::from_str(reply).map_err(|_| {
        ProviderError::Incompatible("the reply to making a playlist was not JSON".into())
    })?;
    reply
        .get("playlistId")
        .and_then(Value::as_str)
        // It goes into requests from here on, so it has to look like one.
        .filter(|raw| is_page_id(raw))
        .map(str::to_owned)
        .ok_or_else(|| {
            ProviderError::Incompatible("YouTube Music did not say which playlist it made".into())
        })
}

/// Reads the reply to a song search.
///
/// Fails only if the reply as a whole is not what a search reply looks
/// like. Single results that cannot be read are skipped.
pub(crate) fn parse_song_search(provider: &ProviderId, reply: &str) -> Result<Vec<Track>> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the search reply was not JSON".into()))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    let sections = reply
        .pointer(
            "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content\
             /sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Incompatible("the search reply had no list of results".into())
        })?;

    let mut tracks = Vec::new();
    let mut skipped = 0_usize;
    // A search with no matches has a message here instead of a shelf.
    let items = sections
        .iter()
        .filter_map(|section| section.pointer("/musicShelfRenderer/contents"))
        .filter_map(Value::as_array)
        .flatten();
    for item in items {
        match item
            .get("musicResponsiveListItemRenderer")
            .and_then(|item| track_from_item(provider, item))
        {
            Some(track) => tracks.push(track),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(skipped, kept = tracks.len(), "skipped unreadable results");
    }
    // Every result being unreadable means the layout changed.
    if tracks.is_empty() && skipped > 0 {
        return Err(ProviderError::Incompatible(
            "none of the search results could be read".into(),
        ));
    }
    Ok(tracks)
}

/// An error the service put in its reply instead of results.
pub(crate) fn reply_error(error: &Value) -> ProviderError {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the service reported an error");
    match error.get("code").and_then(Value::as_u64) {
        Some(429) => ProviderError::RateLimited,
        Some(401) => ProviderError::AuthRequired,
        _ => ProviderError::Other(first_line(message)),
    }
}

/// One row of a results shelf as a track. `None` if it has no title or no
/// id azmusic would be willing to hand to the stream resolver.
pub(crate) fn track_from_item(provider: &ProviderId, item: &Value) -> Option<Track> {
    let columns = item.get("flexColumns")?.as_array()?;
    let runs = |column: &Value| -> Vec<Value> {
        column
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let title_runs = runs(columns.first()?);
    let title: String = title_runs.iter().filter_map(run_text).collect();
    if title.trim().is_empty() {
        return None;
    }

    let raw_id = item
        .pointer("/playlistItemData/videoId")
        .or_else(|| {
            title_runs
                .first()?
                .pointer("/navigationEndpoint/watchEndpoint/videoId")
        })
        .and_then(Value::as_str)?;
    if !is_video_id(raw_id) {
        return None;
    }
    let id = TrackId::new(provider.clone(), raw_id).ok()?;

    let byline = columns.get(1).map(runs).unwrap_or_default();
    let (artists, album, duration) = read_byline(provider, &byline);
    // A playlist's page gives the album a column of its own. Elsewhere
    // that column holds a play count, which links to no album.
    let album = album.or_else(|| read_byline(provider, &runs(columns.get(2)?)).1);
    // On an album's or a playlist's page the length has a column of its
    // own instead of a place in the line under the title.
    let duration = duration.or_else(|| fixed_column(item).and_then(parse_clock));

    Some(Track {
        id,
        title,
        artists,
        album,
        duration,
        artwork: artwork(item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")),
        explicit: is_explicit(item),
        like: like_status(item),
    })
}

/// What a row's column of its own says, which on an album's or a
/// playlist's page is the length.
pub(crate) fn fixed_column(item: &Value) -> Option<&str> {
    item.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text/runs/0/text")
        .and_then(Value::as_str)
}

/// The liked songs as library items. Being on that list is what makes a
/// song liked, so each is marked so whatever its own row says; a row read
/// as "not liked" would offer to like the song again and never to take
/// the like back.
fn liked_tracks(tracks: Vec<Track>) -> Vec<Item> {
    tracks
        .into_iter()
        .map(|mut track| {
            track.like = LikeStatus::Liked;
            Item::Track(track)
        })
        .collect()
}

/// The signed-in user's rating of a row, which the row's menu carries.
pub(crate) fn like_status(item: &Value) -> LikeStatus {
    let status = item
        .pointer("/menu/menuRenderer/topLevelButtons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|button| button.pointer("/likeButtonRenderer/likeStatus")?.as_str());
    match status {
        Some("LIKE") => LikeStatus::Liked,
        Some("DISLIKE") => LikeStatus::Disliked,
        _ => LikeStatus::Indifferent,
    }
}

/// Reads the reply to a request for the queue that follows a track.
///
/// The rows come back in playing order, the track that was asked about
/// first. Fails only if the reply as a whole is not a queue; single rows
/// that cannot be read are skipped.
pub(crate) fn parse_watch_queue(provider: &ProviderId, reply: &str) -> Result<Vec<Track>> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the queue reply was not JSON".into()))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    let rows = reply
        .pointer(
            "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer\
             /watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content\
             /musicQueueRenderer/content/playlistPanelRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Incompatible("the queue reply had no list of tracks".into())
        })?;

    let mut tracks = Vec::new();
    let mut skipped = 0_usize;
    for row in rows {
        // A track with both a song and a video version is wrapped; the
        // version the service would play is the primary one.
        let item = row.get("playlistPanelVideoRenderer").or_else(|| {
            row.pointer(
                "/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer",
            )
        });
        match item.and_then(|item| track_from_queue_row(provider, item)) {
            Some(track) => tracks.push(track),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(
            skipped,
            kept = tracks.len(),
            "skipped unreadable queue rows"
        );
    }
    if tracks.is_empty() && skipped > 0 {
        return Err(ProviderError::Incompatible(
            "none of the tracks in the queue could be read".into(),
        ));
    }
    Ok(tracks)
}

fn track_from_queue_row(provider: &ProviderId, item: &Value) -> Option<Track> {
    let runs = |key: &str| -> Vec<Value> {
        item.pointer(&format!("/{key}/runs"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let title: String = runs("title").iter().filter_map(run_text).collect();
    if title.trim().is_empty() {
        return None;
    }
    let raw_id = item.get("videoId").and_then(Value::as_str)?;
    if !is_video_id(raw_id) {
        return None;
    }
    let id = TrackId::new(provider.clone(), raw_id).ok()?;

    // `Artist • Album • 1991`: the year is neither artist nor album, so it
    // is ignored, and the length has a field of its own.
    let (artists, album, _) = read_byline(provider, &runs("longBylineText"));
    let length: String = runs("lengthText").iter().filter_map(run_text).collect();

    Some(Track {
        id,
        title,
        artists,
        album,
        duration: parse_clock(&length),
        artwork: artwork(item.pointer("/thumbnail/thumbnails")),
        explicit: is_explicit(item),
        like: LikeStatus::Indifferent,
    })
}

/// Whether a row carries the badge for explicit lyrics.
fn is_explicit(item: &Value) -> bool {
    item.get("badges")
        .and_then(Value::as_array)
        .is_some_and(|badges| {
            badges.iter().any(|badge| {
                badge
                    .pointer("/musicInlineBadgeRenderer/icon/iconType")
                    .and_then(Value::as_str)
                    == Some("MUSIC_EXPLICIT_BADGE")
            })
        })
}

/// The cover images in a list of thumbnails, when there is one.
pub(crate) fn artwork(thumbnails: Option<&Value>) -> Artwork {
    Artwork(
        thumbnails
            .and_then(Value::as_array)
            .map(|thumbnails| thumbnails.iter().filter_map(thumbnail).collect())
            .unwrap_or_default(),
    )
}

pub(crate) fn run_text(run: &Value) -> Option<&str> {
    run.get("text").and_then(Value::as_str)
}

/// Whether `url` is an address a picture may be fetched from. The
/// interface loads whatever address it is handed, so one that names a
/// file, something built into the program, or a page sent in the clear
/// is not passed on: only `https://`.
pub(crate) fn is_picture_address(url: &str) -> bool {
    url.starts_with("https://")
}

/// One picture of a list of them. `None` when it has no address or one
/// that is not [`is_picture_address`]; a row whose pictures are all
/// refused has no picture.
fn thumbnail(value: &Value) -> Option<Thumbnail> {
    let size = |key| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let url = value.get("url")?.as_str()?;
    Some(Thumbnail {
        url: is_picture_address(url).then(|| url.to_owned())?,
        width: size("width"),
        height: size("height"),
    })
}

/// Reads the line under a title: `Artist & Artist • Album • 3:07`.
///
/// The line is a list of text runs. Artists and the album link to their
/// pages, which is how they are told apart; the parts are separated by a
/// run holding a bullet. Parts that are neither (a view count, say) are
/// ignored.
pub(crate) fn read_byline(
    provider: &ProviderId,
    runs: &[Value],
) -> (Vec<ArtistRef>, Option<AlbumRef>, Option<Duration>) {
    let mut artists = Vec::new();
    let mut album = None;
    let mut duration = None;

    for (index, part) in runs
        .split(|run| run_text(run).is_some_and(|text| text.trim() == "\u{2022}"))
        .enumerate()
    {
        let whole: String = part.iter().filter_map(run_text).collect();
        // A length leads nowhere. What does is a name, 4:44 included.
        let leads_on = part
            .iter()
            .any(|run| run.get("navigationEndpoint").is_some());
        if !leads_on && let Some(length) = parse_clock(&whole) {
            duration = Some(length);
            continue;
        }
        for run in part {
            let Some(text) = run_text(run) else { continue };
            let page = run.pointer("/navigationEndpoint/browseEndpoint");
            let page_id = page
                .and_then(|page| page.get("browseId"))
                .and_then(Value::as_str);
            let page_type = page
                .and_then(|page| {
                    page.pointer(
                        "/browseEndpointContextSupportedConfigs\
                         /browseEndpointContextMusicConfig/pageType",
                    )
                })
                .and_then(Value::as_str);
            match page_type {
                Some("MUSIC_PAGE_TYPE_ALBUM") => {
                    album = Some(AlbumRef {
                        id: page_id.and_then(|raw| AlbumId::new(provider.clone(), raw).ok()),
                        title: text.to_owned(),
                    });
                }
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => {
                    artists.push(ArtistRef {
                        id: page_id.and_then(|raw| ArtistId::new(provider.clone(), raw).ok()),
                        name: text.to_owned(),
                    });
                }
                // Text with no page: in the first part it is an artist who
                // has none, unless it only joins two names.
                None if index == 0 && !is_joiner(text) => artists.push(ArtistRef {
                    id: None,
                    name: text.trim().to_owned(),
                }),
                _ => {}
            }
        }
    }
    (artists, album, duration)
}

/// Whether `text` only joins two artist names: `" & "`, `", "`.
fn is_joiner(text: &str) -> bool {
    matches!(text.trim(), "" | "&" | ",")
}

/// The longest a song or an episode is taken to be: a thousand hours.
/// A reply can name any figure, and a length near the largest a number
/// holds overflows wherever it is next added to.
pub(crate) const LONGEST: Duration = Duration::from_secs(1000 * 60 * 60);

/// `seconds` as a length, unless it is longer than [`LONGEST`].
pub(crate) fn length_of(seconds: u64) -> Option<Duration> {
    let length = Duration::from_secs(seconds);
    (length <= LONGEST).then_some(length)
}

/// Reads a length written as a clock: `3:07` or `1:02:03`. `None` for
/// one over [`LONGEST`].
pub(crate) fn parse_clock(text: &str) -> Option<Duration> {
    let mut seconds: u64 = 0;
    let mut parts = 0;
    for part in text.trim().split(':') {
        let value: u64 = part.parse().ok()?;
        // Minutes and seconds only go up to 59 once there is a part before
        // them.
        if parts > 0 && value > 59 {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(value)?;
        parts += 1;
    }
    if !(2..=3).contains(&parts) {
        return None;
    }
    length_of(seconds)
}

/// Sorts a `ytmapi-rs` error into the kinds the interface reacts to.
pub(crate) fn provider_error(error: ytmapi_rs::Error) -> ProviderError {
    let message = error.to_string();
    let kind = error.into_kind();
    // The full text can be long and technical. It goes to the log; the
    // interface gets something a person can act on. Three kinds quote the
    // whole reply, which for someone signed in is a page about their
    // account, and the log is what people paste into a bug report: of
    // those only the first line is kept.
    let quotes_the_reply = matches!(
        kind,
        ErrorKind::InvalidResponse { .. }
            | ErrorKind::UnableToParseYtCfg { .. }
            | ErrorKind::UnableToSerializeGoogleOAuthToken { .. }
    );
    if quotes_the_reply {
        tracing::debug!(error = %first_line(&message), "YouTube Music request failed");
    } else {
        tracing::debug!(error = %message, "YouTube Music request failed");
    }
    // An empty page and one that starts with a blank line look the same in
    // the first line, so the length is told as well.
    if let ErrorKind::UnableToParseYtCfg { ytcfg } = &kind {
        tracing::warn!(
            bytes = ytcfg.len(),
            "the YouTube Music page had no settings that could be read"
        );
    }
    match kind {
        ErrorKind::Web { .. } | ErrorKind::Io(_) => {
            ProviderError::Network("YouTube Music could not be reached".into())
        }
        ErrorKind::OAuthTokenExpired { .. } => ProviderError::AuthExpired,
        ErrorKind::OtherErrorCodeInResponse { code: 429, .. } => ProviderError::RateLimited,
        ErrorKind::OtherErrorCodeInResponse { code: 401, .. } => ProviderError::AuthRequired,
        // The response was not shaped the way the parser expects, which is
        // what a change on YouTube's side looks like.
        ErrorKind::JsonParsing(_)
        | ErrorKind::InvalidResponse { .. }
        | ErrorKind::UnableToParseYtCfg { .. }
        | ErrorKind::NoVisitorData
        | ErrorKind::ApiStatusFailed => ProviderError::Incompatible(first_line(&message)),
        _ => ProviderError::Other(first_line(&message)),
    }
}

/// `ytmapi-rs` errors can carry the whole response. Keep what fits on a
/// line of the interface.
fn first_line(message: &str) -> String {
    const LIMIT: usize = 200;
    let line = message.lines().next().unwrap_or_default();
    match line.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A session as an account of this name, made up here: nothing is
    /// fetched to build it.
    fn made_up_session(catalog: &Catalog, name: &str) -> Arc<Session> {
        let token: BrowserToken = serde_json::from_value(json!({
            "sapisid": "made-up",
            "client_version": "1.20261201.01.00",
            "cookies": "SAPISID=made-up; SID=also-made-up",
        }))
        .expect("a token");
        Arc::new(Session {
            client: YtMusicBuilder::new_with_client(catalog.http(HeaderMap::new()).unwrap())
                .with_auth_token(token)
                .build()
                .expect("a connection"),
            account: Account {
                name: name.into(),
                avatar_url: None,
                premium: None,
            },
        })
    }

    #[test]
    fn a_refusal_ends_only_the_sign_in_it_was_made_with() {
        let catalog = Catalog::default();
        let refuse = |session: &Arc<Session>| {
            catalog
                .settle::<()>(Some(session), Err(ProviderError::AuthRequired))
                .unwrap_err()
        };
        let name = || catalog.account().map(|account| account.name);
        // The same account twice is still two sign-ins.
        let first = made_up_session(&catalog, "A");
        let second = made_up_session(&catalog, "A");

        // Asked as the first, answered once the second is there.
        catalog.set_session(Some(first.clone()));
        catalog.set_session(Some(second.clone()));
        let late = refuse(&first);
        assert!(matches!(late, ProviderError::Other(_)), "{late}");
        assert_eq!(name().as_deref(), Some("A"));
        assert!(!catalog.expired());

        // The one signed in is refused, by two requests at once.
        assert_eq!(refuse(&second), ProviderError::AuthExpired);
        assert_eq!(name(), None);
        assert!(catalog.expired());
        assert_eq!(refuse(&second), ProviderError::AuthExpired);

        // Signed in again, and then out: neither is undone.
        catalog.set_session(Some(first));
        assert!(!catalog.expired());
        assert!(matches!(refuse(&second), ProviderError::Other(_)));
        assert!(catalog.account().is_some());
        catalog.sign_out();
        assert!(matches!(refuse(&second), ProviderError::Other(_)));
        assert!(!catalog.expired(), "signed out, not run out");

        // Nobody signed in is told to sign in, and other failures pass.
        let asked = catalog.settle::<()>(None, Err(ProviderError::AuthRequired));
        assert_eq!(asked, Err(ProviderError::AuthRequired));
        let asked = catalog.settle::<()>(Some(&second), Err(ProviderError::RateLimited));
        assert_eq!(asked, Err(ProviderError::RateLimited));
    }

    /// A part of a library: a page of tiles, one an album, and how it says
    /// that it goes on.
    fn library_part_of(albums: &[usize], more: Option<&str>) -> String {
        let tile = |n: &usize| {
            json!({ "musicTwoRowItemRenderer": {
                "title": { "runs": [{ "text": format!("Album {n}") }] },
                "navigationEndpoint": { "browseEndpoint": {
                    "browseId": format!("MPREb_{n:011}"),
                    "browseEndpointContextSupportedConfigs": {
                        "browseEndpointContextMusicConfig": {
                            "pageType": "MUSIC_PAGE_TYPE_ALBUM" } } } } } })
        };
        let mut grid = json!({ "items": albums.iter().map(tile).collect::<Vec<_>>() });
        if let Some(more) = more {
            grid["continuations"] = json!([{ "nextContinuationData": { "continuation": more } }]);
        }
        json!({ "continuationContents": { "gridContinuation": grid } }).to_string()
    }

    #[tokio::test]
    async fn a_long_list_is_read_on_until_it_ends_and_never_ends_unsaid() {
        let provider = ProviderId::new("ytmusic").unwrap();
        // Five parts of two albums, asked for by their numbers.
        let part = |number: usize| {
            let more = (number < 5).then(|| (number + 1).to_string());
            library_part_of(&[number * 2, number * 2 + 1], more.as_deref())
        };
        let asks = std::cell::Cell::new(0);
        let read = async |parts: usize, answer: &dyn Fn(usize) -> Result<String>| {
            asks.set(0);
            let first = listing::parse_listing(&provider, &part(1), "library").unwrap();
            let listing = read_on(&provider, "library", first, parts, |more| {
                asks.set(asks.get() + 1);
                let More::SamePage(token) = more else {
                    panic!("a token of the old style")
                };
                std::future::ready(answer(token.parse().unwrap()))
            })
            .await;
            let items: usize = listing.shelves.iter().map(|shelf| shelf.items.len()).sum();
            (items, listing.more, asks.get())
        };
        let goes_on = |number: usize| Some(More::SamePage(number.to_string()));

        // To the end, and no further than was said.
        assert_eq!(read(20, &|n| Ok(part(n))).await, (10, None, 4));
        assert_eq!(read(2, &|n| Ok(part(n))).await, (6, goes_on(4), 2));
        // A part that cannot be had or read is still to come.
        let lost = |n| match n {
            3 => Err(ProviderError::Network("gone".into())),
            n => Ok(part(n)),
        };
        assert_eq!(read(20, &lost).await, (4, goes_on(3), 2));
        let garbled = |n| Ok(if n == 3 { "<html>".into() } else { part(n) });
        assert_eq!(read(20, &garbled).await, (4, goes_on(3), 2));
        // One with nothing in it is the end, and so is one that leads
        // back to itself.
        let empty = |n| {
            Ok(if n == 3 {
                library_part_of(&[], Some("4"))
            } else {
                part(n)
            })
        };
        assert_eq!(read(20, &empty).await, (4, None, 2));
        let round = |n: usize| Ok(library_part_of(&[n], Some(&n.to_string())));
        assert_eq!(read(20, &round).await, (3, None, 1));
    }

    #[tokio::test]
    async fn the_songs_of_a_playlist_are_read_on_in_the_same_way() {
        let provider = ProviderId::new("ytmusic").unwrap();
        let part = |songs: &[usize], more: Option<usize>| {
            let row = |n: &usize| {
                json!({ "musicResponsiveListItemRenderer": {
                    "playlistItemData": { "videoId": format!("song{n:07}") },
                    "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": {
                        "text": { "runs": [{ "text": format!("Song {n}") }] } } }] } })
            };
            let mut rows: Vec<Value> = songs.iter().map(row).collect();
            if let Some(more) = more {
                rows.push(
                    json!({ "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": more.to_string() } } } }),
                );
            }
            json!({ "onResponseReceivedActions": [
                { "appendContinuationItemsAction": { "continuationItems": rows } }] })
            .to_string()
        };
        let goes_on = |number: usize| Some(More::Token(number.to_string()));
        let read = async |parts: usize, answer: &dyn Fn(usize) -> Result<String>| {
            let mut tracks = Vec::new();
            let more = read_tracks_on(&provider, &mut tracks, goes_on(2), parts, |more| {
                let More::Token(token) = more else {
                    panic!("a token of the new style")
                };
                std::future::ready(answer(token.parse().unwrap()))
            })
            .await;
            (tracks.len(), more)
        };
        let to_five = |n: usize| part(&[n * 2, n * 2 + 1], (n < 5).then_some(n + 1));
        assert_eq!(read(20, &|n| Ok(to_five(n))).await, (8, None));
        assert_eq!(read(3, &|n| Ok(to_five(n))).await, (6, goes_on(5)));
        let lost = |n| match n {
            4 => Err(ProviderError::Network("gone".into())),
            n => Ok(to_five(n)),
        };
        assert_eq!(read(20, &lost).await, (4, goes_on(4)));
        let garbled = |n| Ok(if n == 4 { "<html>".into() } else { to_five(n) });
        assert_eq!(read(20, &garbled).await, (4, goes_on(4)));
        assert_eq!(read(20, &|n| Ok(part(&[n], Some(n)))).await, (1, None));
        assert_eq!(read(20, &|_| Ok(part(&[], Some(9)))).await, (0, None));
    }

    #[test]
    fn how_to_go_on_comes_back_as_it_was_given() {
        for more in [
            More::SamePage("4qmF gs%3D".into()),
            More::Token("4qmF gs%3D".into()),
        ] {
            assert_eq!(read_more(&written(&more)), Some(more));
        }
        for never_given in ["", "page", "4qmFgsw", "Page 4qmFgsw"] {
            assert_eq!(read_more(never_given), None, "{never_given:?}");
        }
    }

    /// The first page and every later part each say in their own way how
    /// to go on.
    #[tokio::test]
    async fn a_song_is_found_wherever_it_stands_in_a_long_playlist() {
        let row = |video: &str, entry: String| {
            json!({ "musicResponsiveListItemRenderer": {
                "playlistItemData": { "videoId": video, "playlistSetVideoId": entry } } })
        };
        // The song is on the fourth part and, a second time, on the last.
        let part = |number: usize, last: usize| {
            let mut rows = vec![row("abcdefghijk", format!("other-{number}"))];
            if number == 4 || number == last {
                rows.push(row("dQw4w9WgXcQ", format!("wanted-{number}")));
            }
            if number < last {
                rows.push(
                    json!({ "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": (number + 1).to_string() } } } }),
                );
            }
            rows
        };
        for (last, found, asked) in [
            (6, vec!["wanted-4", "wanted-6"], 5),
            // No further than a playlist is shown.
            (PLAYLIST_PARTS + 50, vec!["wanted-4"], PLAYLIST_PARTS),
        ] {
            let first = json!({ "contents": { "twoColumnBrowseResultsRenderer": {
                "secondaryContents": { "sectionListRenderer": { "contents": [
                    { "musicPlaylistShelfRenderer": { "contents": part(1, last) } }] } } } } });
            let asks = std::cell::Cell::new(0);
            let entries = entries_of(&first.to_string(), &["dQw4w9WgXcQ"], |more| {
                asks.set(asks.get() + 1);
                let More::Token(token) = more else {
                    panic!("a token of the new style")
                };
                let rows = part(token.parse().unwrap(), last);
                std::future::ready(Ok(json!({ "onResponseReceivedActions": [
                    { "appendContinuationItemsAction": { "continuationItems": rows } }] })
                .to_string()))
            })
            .await
            .unwrap();
            let places: Vec<&str> = entries.iter().map(|(_, place)| place.as_str()).collect();
            assert_eq!(places, found);
            assert_eq!(asks.get(), asked);
        }
    }

    /// Every way a request is made, against a service that takes the
    /// connection and never says a word. The stand-in is named as the
    /// proxy, so nothing reaches for YouTube.
    #[tokio::test]
    async fn a_service_that_never_answers_is_given_up() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let catalog = Catalog {
            wait: Duration::from_millis(300),
            stand_in: Some(format!("http://{}", silent.local_addr().unwrap())),
            ..Catalog::default()
        };
        let provider = ProviderId::new("ytmusic").unwrap();
        let given_up = ProviderError::Network("YouTube Music did not answer in time".into());
        let asked = async {
            // Signed out, where the connection itself is what hangs.
            let error = catalog.search_songs(&provider, "anything").await;
            assert_eq!(error.unwrap_err(), given_up);
            // Signing in.
            let error = catalog.sign_in("SAPISID=made-up; SID=x").await;
            assert_eq!(error.unwrap_err(), given_up);
            assert_eq!(catalog.account(), None);
            // And as an account, which the silence does not sign out.
            catalog.set_session(Some(made_up_session(&catalog, "A")));
            let error = catalog.search_songs(&provider, "anything").await;
            assert_eq!(error.unwrap_err(), given_up);
            let error = catalog.landing(&provider, Landing::Home).await;
            assert_eq!(error.unwrap_err(), given_up);
            let error = catalog.report_played("dQw4w9WgXcQ").await;
            assert_eq!(error.unwrap_err(), given_up);
            assert!(catalog.account().is_some());
            assert!(!catalog.expired());
        };
        tokio::time::timeout(Duration::from_secs(20), asked)
            .await
            .expect("every one of them is given up");
        // They did get as far as the stand-in, all five.
        for _ in 0..5 {
            let (mut asking, _) = silent.accept().await.unwrap();
            let mut said = String::new();
            use tokio::io::AsyncReadExt;
            asking.read_to_string(&mut said).await.unwrap();
            assert!(said.starts_with("CONNECT music.youtube.com:443"), "{said}");
        }
    }

    /// Those who wait for one connection do not wait in turn.
    #[tokio::test]
    async fn several_who_wait_for_the_connection_are_given_up_together() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let catalog = Catalog {
            wait: Duration::from_millis(500),
            stand_in: Some(format!("http://{}", silent.local_addr().unwrap())),
            ..Catalog::default()
        };
        let started = std::time::Instant::now();
        let (a, b, c, d, e, f) = tokio::join!(
            catalog.anonymous(),
            catalog.anonymous(),
            catalog.anonymous(),
            catalog.anonymous(),
            catalog.anonymous(),
            catalog.anonymous(),
        );
        assert!([a, b, c, d, e, f].iter().all(|answer| answer.is_err()));
        // One after another they would have taken three seconds.
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    /// A trimmed recording of a real reply to a song search: an ordinary
    /// song, a song whose artist is named like the search, a music video
    /// (no album, a view count instead) and an explicit song.
    const RECORDED: &str = include_str!("fixtures/search_songs.json");

    fn provider() -> ProviderId {
        ProviderId::new(crate::PROVIDER_ID).unwrap()
    }

    #[tokio::test]
    async fn a_signed_out_request_says_no_to_consent() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let client = Catalog::default().http(signed_out_headers()).unwrap();
        let asked = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(request).unwrap().to_lowercase()
        });
        client.get_query(&address, [], &()).await.unwrap();
        assert!(asked.await.unwrap().contains("cookie: socs=cai\r\n"));
    }

    #[test]
    fn the_reply_to_making_a_playlist_gives_its_id() {
        // Built by hand in the shape the web app is known to get: no
        // reply from the service itself has been seen.
        let reply = json!({ "playlistId": "PLx9_made-here" }).to_string();
        assert_eq!(created_playlist(&reply).unwrap(), "PLx9_made-here");
        for bad in [
            json!({}).to_string(),
            json!({ "playlistId": 7 }).to_string(),
            json!({ "playlistId": "" }).to_string(),
            // Not something to put in a request.
            json!({ "playlistId": "PL1&list=PL2" }).to_string(),
            "not json".to_owned(),
        ] {
            assert!(matches!(
                created_playlist(&bad),
                Err(ProviderError::Incompatible(_))
            ));
        }
    }

    #[test]
    fn an_edit_the_service_did_not_make_is_an_error() {
        let done = json!({ "status": "STATUS_SUCCEEDED" }).to_string();
        assert!(edit_outcome(&done).is_ok());
        // A reply that names no status is taken as done.
        assert!(edit_outcome("{}").is_ok());
        let failed = json!({ "status": "STATUS_FAILED" }).to_string();
        assert!(edit_outcome(&failed).is_err());
    }

    #[test]
    fn a_page_in_place_of_an_answer_is_no_rating() {
        let taken = json!({ "responseContext": {}, "actions": [] }).to_string();
        assert!(rate_outcome(&taken).is_ok());
        let turned_away = "<html><title>Sorry...</title></html>";
        let error = rate_outcome(turned_away).unwrap_err();
        assert!(matches!(error, ProviderError::Incompatible(_)), "{error}");
        assert!(rate_outcome("").is_err());
    }

    #[test]
    fn every_song_among_the_liked_songs_is_liked() {
        // Rows read without a rating, as a search's are.
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        assert!(!tracks.is_empty());
        assert!(tracks.iter().all(|track| track.like != LikeStatus::Liked));
        let items = liked_tracks(tracks);
        assert!(
            items
                .iter()
                .all(|item| matches!(item, Item::Track(track) if track.like == LikeStatus::Liked))
        );
    }

    /// A reply holding the given rows.
    fn reply_with(rows: serde_json::Value) -> String {
        json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": {
            "content": { "sectionListRenderer": { "contents": [
                { "musicShelfRenderer": { "contents": rows } }
            ] } }
        } } ] } } })
        .to_string()
    }

    /// A row with a title, a video id and byline runs.
    fn row(title: &str, video_id: &str, byline: serde_json::Value) -> serde_json::Value {
        let column = |runs: serde_json::Value| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } });
        json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [ column(json!([{ "text": title }])), column(byline) ],
            "playlistItemData": { "videoId": video_id }
        } })
    }

    #[test]
    fn reads_a_recorded_reply() {
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        assert_eq!(tracks.len(), 4);

        let song = &tracks[0];
        assert_eq!(song.id.to_string(), "ytmusic:pzH_HcUfuiI");
        assert_eq!(song.title, "Paper Lanterns");
        assert_eq!(song.artist_line(), "Green Day");
        assert_eq!(
            song.artists[0].id.as_ref().unwrap().to_string(),
            "ytmusic:UC4JNeITH4P7G51C1hJoG6vQ"
        );
        let album = song.album.as_ref().unwrap();
        assert_eq!(album.title, "1,039 / Smoothed out Slappy Hours");
        assert_eq!(
            album.id.as_ref().unwrap().to_string(),
            "ytmusic:MPREb_bSAQXEE4uF4"
        );
        assert_eq!(song.duration, Some(Duration::from_secs(144)));
        assert!(!song.explicit);
        assert_eq!(song.artwork.0.len(), 2);
        assert_eq!(song.artwork.0[1].width, Some(120));
    }

    #[test]
    fn a_music_video_among_the_songs_is_kept_without_an_album() {
        // This is the row that made the whole search fail before replies
        // were read here.
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        let video = &tracks[2];
        assert_eq!(video.title, "Magnetic");
        assert_eq!(video.artist_line(), "ILLIT");
        assert!(video.album.is_none(), "a view count is not an album");
        assert_eq!(video.duration, Some(Duration::from_secs(189)));
    }

    #[test]
    fn reads_the_explicit_badge() {
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        assert!(tracks[3].explicit);
        assert!(!tracks[1].explicit);
    }

    #[test]
    fn reads_several_artists_and_artists_without_a_page() {
        let artist = |name: &str, id: &str| {
            json!({ "text": name, "navigationEndpoint": { "browseEndpoint": {
                "browseId": id,
                "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                    "pageType": "MUSIC_PAGE_TYPE_ARTIST" } } } } })
        };
        let byline = json!([
            artist("Nadia Rowe", "UCaaaaaaaaaaaaaaaaaaaaaa"),
            { "text": ", " },
            { "text": "Someone Without A Page" },
            { "text": " & " },
            artist("Koji Arai", "UCbbbbbbbbbbbbbbbbbbbbbb"),
            { "text": " \u{2022} " },
            { "text": "1:02:03" }
        ]);
        let reply = reply_with(json!([row("Low Tide", "abcdefghijk", byline)]));
        let tracks = parse_song_search(&provider(), &reply).unwrap();
        let names: Vec<_> = tracks[0].artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Nadia Rowe", "Someone Without A Page", "Koji Arai"]);
        assert!(tracks[0].artists[1].id.is_none());
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(3723)));
    }

    /// There is an album called 4:44, and an artist called 3:33.
    #[test]
    fn a_name_that_reads_as_a_clock_is_still_a_name() {
        let link = |text: &str, id: &str, kind: &str| {
            json!({ "text": text, "navigationEndpoint": { "browseEndpoint": {
                "browseId": id,
                "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                    "pageType": kind } } } } })
        };
        let album = link("4:44", "MPREb_madeup", "MUSIC_PAGE_TYPE_ALBUM");
        let byline = json!([
            link("3:33", "UCaaaaaaaaaaaaaaaaaaaaaa", "MUSIC_PAGE_TYPE_ARTIST"),
            { "text": " \u{2022} " },
            album,
            { "text": " \u{2022} " },
            { "text": "4:55" }
        ]);
        let reply = reply_with(json!([row("Low Tide", "abcdefghijk", byline)]));
        let track = parse_song_search(&provider(), &reply).unwrap().remove(0);
        assert_eq!(track.artist_line(), "3:33");
        assert_eq!(
            track.album.map(|album| album.title).as_deref(),
            Some("4:44")
        );
        assert_eq!(track.duration, Some(Duration::from_secs(295)));

        // A queue says no length in that line, and a playlist has the
        // album in a column of its own.
        let mut queued = queue_row("Low Tide", "abcdefghijk");
        queued["longBylineText"]["runs"][2] = album.clone();
        let reply = queue_with(json!([{ "playlistPanelVideoRenderer": queued }]));
        let track = parse_watch_queue(&provider(), &reply).unwrap().remove(0);
        assert_eq!(
            track.album.map(|album| album.title).as_deref(),
            Some("4:44")
        );
        let mut listed = row("Low Tide", "abcdefghijk", json!([{ "text": "Someone" }]));
        listed["musicResponsiveListItemRenderer"]["flexColumns"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "musicResponsiveListItemFlexColumnRenderer": {
                "text": { "runs": [album] } } }));
        let track =
            track_from_item(&provider(), &listed["musicResponsiveListItemRenderer"]).unwrap();
        assert_eq!(
            track.album.map(|album| album.title).as_deref(),
            Some("4:44")
        );
        assert_eq!(track.duration, None);
    }

    #[test]
    fn skips_rows_it_cannot_read_and_keeps_the_rest() {
        let reply = reply_with(json!([
            row("Good", "abcdefghijk", json!([{ "text": "Someone" }])),
            row("Bad id", "--exec=rm -rf", json!([])),
            row("", "abcdefghijk", json!([])),
            { "somethingElseEntirely": {} },
            row("No byline at all", "ABCDEFGHIJK", json!([])),
        ]));
        let tracks = parse_song_search(&provider(), &reply).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Good", "No byline at all"]);
        assert!(tracks[1].artists.is_empty());
        assert_eq!(tracks[1].duration, None);
    }

    #[test]
    fn a_search_with_no_matches_is_empty_not_an_error() {
        let reply = json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ {
            "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "messageRenderer": { "text": { "runs": [{ "text": "No results" }] } } }
            ] } } } } ] } } })
        .to_string();
        assert!(parse_song_search(&provider(), &reply).unwrap().is_empty());
    }

    #[test]
    fn a_reply_in_another_shape_is_an_incompatibility() {
        for reply in ["<html>", "{}", r#"{"contents":{"somethingNew":{}}}"#] {
            assert!(
                matches!(
                    parse_song_search(&provider(), reply),
                    Err(ProviderError::Incompatible(_))
                ),
                "{reply:?}"
            );
        }
        // Rows are there, but none of them can be read.
        let reply = reply_with(json!([{ "newKindOfRow": {} }, { "newKindOfRow": {} }]));
        assert!(matches!(
            parse_song_search(&provider(), &reply),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn an_error_in_the_reply_is_sorted_by_its_code() {
        let reply = |code: u64| json!({ "error": { "code": code, "message": "no" } }).to_string();
        assert!(matches!(
            parse_song_search(&provider(), &reply(429)),
            Err(ProviderError::RateLimited)
        ));
        assert!(matches!(
            parse_song_search(&provider(), &reply(401)),
            Err(ProviderError::AuthRequired)
        ));
        assert!(matches!(
            parse_song_search(&provider(), &reply(500)),
            Err(ProviderError::Other(_))
        ));
    }

    #[test]
    fn reads_clock_lengths() {
        assert_eq!(parse_clock("3:07"), Some(Duration::from_secs(187)));
        assert_eq!(parse_clock("0:45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_clock("1:02:03"), Some(Duration::from_secs(3723)));
        assert_eq!(parse_clock(" 10:00 "), Some(Duration::from_secs(600)));
    }

    #[test]
    fn a_clock_over_a_thousand_hours_is_not_a_length() {
        assert_eq!(parse_clock("1000:00:00"), Some(LONGEST));
        for bad in [
            "1000:00:01",
            "60001:00",
            "18446744073709551615:00",
            "5124095576030431:00:15",
            "18446744073709551615:59:59",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad:?} was accepted");
        }
    }

    #[test]
    fn only_a_picture_sent_over_https_is_passed_on() {
        let pictures = json!([
            { "url": "file:///home/someone/.ssh/id_ed25519", "width": 60, "height": 60 },
            { "url": "qrc:/qt/qml/Main.qml" },
            { "url": "http://i.ytimg.example/vi/aaaaaaaaaaa/default.jpg" },
            { "url": "HTTPS://i.ytimg.example/shouting.jpg" },
            { "url": " https://i.ytimg.example/led-by-a-space.jpg" },
            { "url": "//i.ytimg.example/no-scheme.jpg" },
            { "url": "javascript:alert(1)" },
            { "url": "data:image/png;base64,AAAA" },
            { "url": 7 },
            { "width": 120 },
            { "url": "https://i.ytimg.example/vi/aaaaaaaaaaa/hqdefault.jpg", "width": 400, "height": 225 },
        ]);
        let kept = artwork(Some(&pictures));
        assert_eq!(
            kept.0,
            [Thumbnail {
                url: "https://i.ytimg.example/vi/aaaaaaaaaaa/hqdefault.jpg".into(),
                width: Some(400),
                height: Some(225),
            }]
        );

        // A row whose pictures are all refused is still a row, with none.
        let mut refused = row("Low Tide", "abcdefghijk", json!([{ "text": "Someone" }]));
        refused["musicResponsiveListItemRenderer"]["thumbnail"] = json!({
        "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
            { "url": "file:///etc/passwd" },
            { "url": "http://i.ytimg.example/a.jpg" },
        ]}}});
        let tracks = parse_song_search(&provider(), &reply_with(json!([refused]))).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artwork, Artwork::default());
        // And a queue's rows, whose pictures sit elsewhere, are held to it.
        let mut queued = queue_row("Plain", "aaaaaaaaaaa");
        queued["thumbnail"] = json!({ "thumbnails": [
            { "url": "http://i.ytimg.example/a.jpg" },
            { "url": "https://i.ytimg.example/b.jpg" },
        ]});
        let reply = queue_with(json!([{ "playlistPanelVideoRenderer": queued }]));
        let tracks = parse_watch_queue(&provider(), &reply).unwrap();
        let addresses: Vec<_> = tracks[0].artwork.0.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(addresses, ["https://i.ytimg.example/b.jpg"]);
    }

    /// No reply for the uploads could be recorded, so what is held to is
    /// what azmusic asks: the page the web app opens for uploaded songs,
    /// and no other part's.
    #[test]
    fn the_uploads_are_asked_for_as_a_page_of_their_own() {
        assert_eq!(
            library_page(LibrarySection::Uploads),
            Some("FEmusic_library_privately_owned_tracks")
        );
        let others = [
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::History,
            LibrarySection::Podcasts,
        ];
        for other in others {
            let page = library_page(other);
            assert!(page.is_some(), "{other:?}");
            assert_ne!(page, library_page(LibrarySection::Uploads), "{other:?}");
        }
        // The liked songs are a playlist, not a page of lists.
        assert_eq!(library_page(LibrarySection::Liked), None);
    }

    #[test]
    fn rejects_text_that_is_not_a_clock() {
        // A bare number is not a length: it could be an artist's name.
        for bad in [
            "", "abc", "45", "3:", ":07", "3:75", "1:2:3:4", "-1:00", "3.5",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad:?} was accepted");
        }
    }

    #[test]
    fn long_messages_are_cut_to_one_line() {
        let long = format!("{}\nsecond line", "x".repeat(500));
        let cut = first_line(&long);
        assert!(cut.ends_with("..."));
        assert_eq!(cut.chars().count(), 203);
        assert_eq!(first_line("short"), "short");
    }

    /// A trimmed recording of a real reply to a request for the queue that
    /// follows a track: the track itself, an explicit song from the same
    /// album, and two songs by other artists.
    const RECORDED_QUEUE: &str = include_str!("fixtures/watch_queue.json");

    #[test]
    fn reads_a_recorded_queue() {
        let tracks = parse_watch_queue(&provider(), RECORDED_QUEUE).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Paper Lanterns",
                "Going to Pasalacqua",
                "Shallow",
                "Nothing from Something (2008 Remaster)"
            ]
        );

        let seed = &tracks[0];
        assert_eq!(seed.id.to_string(), "ytmusic:pzH_HcUfuiI");
        assert_eq!(seed.artist_line(), "Green Day");
        // The year at the end of the line is not taken for an artist.
        assert_eq!(seed.artists.len(), 1);
        let album = seed.album.as_ref().unwrap();
        assert_eq!(album.title, "1,039 / Smoothed out Slappy Hours");
        assert_eq!(
            album.id.as_ref().unwrap().to_string(),
            "ytmusic:MPREb_bSAQXEE4uF4"
        );
        assert_eq!(seed.duration, Some(Duration::from_secs(144)));
        assert!(!seed.explicit);
        assert_eq!(seed.artwork.0.len(), 2);

        assert!(tracks[1].explicit);
        assert_eq!(tracks[2].artist_line(), "Unwritten Law");
        assert_eq!(tracks[2].duration, Some(Duration::from_secs(193)));
    }

    /// A queue reply holding the given rows.
    fn queue_with(rows: serde_json::Value) -> String {
        json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
            "watchNextTabbedResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "musicQueueRenderer": { "content": { "playlistPanelRenderer": { "contents": rows } } }
            } } } ] }
        } } } })
        .to_string()
    }

    fn queue_row(title: &str, video_id: &str) -> serde_json::Value {
        json!({
            "title": { "runs": [{ "text": title }] },
            "longBylineText": { "runs": [{ "text": "Someone" }, { "text": " \u{2022} " }, { "text": "2001" }] },
            "lengthText": { "runs": [{ "text": "1:05" }] },
            "videoId": video_id
        })
    }

    #[test]
    fn a_queue_keeps_what_it_can_read() {
        let reply = queue_with(json!([
            { "playlistPanelVideoRenderer": queue_row("Plain", "aaaaaaaaaaa") },
            // A song that also has a video is wrapped.
            { "playlistPanelVideoWrapperRenderer": { "primaryRenderer": {
                "playlistPanelVideoRenderer": queue_row("Wrapped", "bbbbbbbbbbb")
            } } },
            { "playlistPanelVideoRenderer": queue_row("Bad id", "not an id") },
            { "automixPreviewVideoRenderer": {} },
        ]));
        let tracks = parse_watch_queue(&provider(), &reply).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Plain", "Wrapped"]);
        assert_eq!(tracks[0].artist_line(), "Someone");
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(65)));
    }

    #[test]
    fn a_queue_that_cannot_be_read_at_all_is_an_error() {
        for reply in [
            "not json".to_owned(),
            json!({ "contents": {} }).to_string(),
            queue_with(json!([{ "somethingNew": {} }])),
        ] {
            assert!(
                matches!(
                    parse_watch_queue(&provider(), &reply),
                    Err(ProviderError::Incompatible(_))
                ),
                "{reply}"
            );
        }
        // No rows at all is an empty queue, not a changed layout.
        assert!(
            parse_watch_queue(&provider(), &queue_with(json!([])))
                .unwrap()
                .is_empty()
        );
    }
}
