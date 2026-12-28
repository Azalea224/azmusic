// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Lyrion provider: the music library of a Lyrion Music Server, which
//! was Logitech Media Server and SqueezeCenter before. The server is
//! mostly a controller for network players; azmusic uses it as a place
//! music comes from and controls none of them.
//!
//! - Signing in takes the server's address, and a user name and password
//!   if its owner has set one (`address` has the rule for what counts as
//!   an address). Most servers have none and ask nobody who they are; what
//!   is typed besides the address is then neither sent nor kept.
//! - **A password is kept and sent as it is.** Lyrion has HTTP Basic and
//!   nothing else: no session, no key to keep in the password's place. So
//!   for a server that asks for one, the address, the user name and the
//!   password itself are what the [`SecretStore`] holds, and the password
//!   goes in the `Authorization` header of every request (`api`), the
//!   audio's included, and in no address, log line or error. It is sent
//!   over `https`, or over plain `http` to this computer or one on the
//!   user's own network, and never where a server points. To a server
//!   anywhere else that has no `https`, signing in is refused in words.
//! - Covers are fetched here and handed out as files (`covers`).
//! - A song is the file the server has, played and saved as it is. A song
//!   that is a part of a longer file, as a cue sheet has it, is asked for
//!   as an MP3 the server makes of that part, and cannot be saved.
//! - A favourite is a like. There is no dislike: one only takes the
//!   favourite back.
//! - The server's numbers for things hold until its library is cleared and
//!   scanned afresh. A song's id here notices that (`items::SongId`).
//! - Changing a playlist has pitfalls on the server's side, each with a
//!   guard here: [`Provider::playlist_edit`] and the ones beside it say
//!   which.
//!
//! It was written against Lyrion Music Server 9.1.1, whose replies are the
//! recordings the tests read, and tried with it.
//!
//! azmusic is not affiliated with or endorsed by the Lyrion project.

mod address;
mod api;
mod covers;
mod items;
mod save;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, LikeStatus, Lyrics, Page, Playlist, PlaylistId,
    ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Capabilities, Capability, Credentials, LibrarySection, Needed, NewPlaylist,
    Playback, Provider, ProviderError, ResolveOptions, Result, SaveTarget, SavedFile, SecretStore,
    ServerSignIn, SignInMethod, SourceKind, StreamDescriptor,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use url::Url;

use api::{Answer, Http, Login, Session};
use covers::Covers;
use items::{Kind, Pictures, Reader, Row, SongId};
use save::{Limits, Workplace};

/// The provider id that prefixes every Lyrion item id, and the name the
/// sign-in is kept under.
pub const PROVIDER_ID: &str = "lyrion";

/// How many items are asked for at a time.
const PAGE: usize = 500;

/// The most of one part of the library that is read, and of an artist's or
/// an album's.
const MOST_OF_LIBRARY: usize = 2_000;

/// The most songs of a playlist that are read. One past that is neither
/// shown nor removed.
const MOST_OF_PLAYLIST: usize = 5_000;

/// The most favourites that are read, in at most so many folders.
const MOST_OF_FAVOURITES: usize = 500;
const MOST_FOLDERS: usize = 20;

/// How many favourites are looked up at once. The server does one thing
/// at a time.
const AT_ONCE: usize = 4;

/// How long what is a favourite is taken to be known. Another program may
/// change it, and a page of songs should not wait for the list each time.
const KNOWN_FOR: Duration = Duration::from_secs(60);

/// How often one song is taken from the favourites, which can hold it more
/// than once.
const MOST_TIMES: usize = 20;

/// How long a shelf is on the home page and an artist's page.
const SHELF: usize = 20;

/// How many results of one kind a search for that kind alone gives.
const MANY: usize = 200;

/// The fields asked for with a song: its address, everyone credited and
/// their ids, the album and its id, the length, whether it is of another
/// service, the cover's id, the kind of file and the bitrate. The server
/// gives no list of songs at all if the album is left out of this.
const SONG_FIELDS: &str = "tags:uASledxcor";

/// The same with the words in the song's tags.
const SONG_AND_WORDS: &str = "tags:uASledxcorw";

/// The name, the year, the cover's id and who the album is by.
const ALBUM_FIELDS: &str = "tags:lyjaaSS";

/// The address, and whether and of what other service a playlist is.
const PLAYLIST_FIELDS: &str = "tags:uxE";

/// What the server is asked to make of a part of a longer file, and at how
/// many kbit/s: the most there is.
const PART_AS: &str = "download.mp3";
const PART_BITRATE: u32 = 320;

/// What is kept in the [`SecretStore`], as JSON. The crate's own words say
/// why the password is in it.
#[derive(Serialize, Deserialize)]
struct Kept {
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login: Option<KeptLogin>,
}

#[derive(Serialize, Deserialize)]
struct KeptLogin {
    username: String,
    password: String,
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

/// The Lyrion provider. See the crate's own words for what it does.
pub struct LyrionProvider {
    id: ProviderId,
    http: Http,
    secrets: Arc<dyn SecretStore>,
    covers: Covers,
    standing: Mutex<Standing>,
    /// Held through a sign-in or a sign-out, so that two do not mix.
    changing: Mutex<()>,
    /// Held while a playlist or the favourites are changed: both are
    /// changed by the place something has, which must not move meanwhile.
    editing: Mutex<()>,
    /// What a server is held to while a song is saved.
    limits: Limits,
}

impl std::fmt::Debug for LyrionProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LyrionProvider").finish_non_exhaustive()
    }
}

impl LyrionProvider {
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
            editing: Mutex::default(),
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
                    tracing::warn!(%error, "could not look for a saved Lyrion sign-in");
                    None
                }
            };
            *standing = kept
                .and_then(|kept| {
                    let base = Url::parse(&kept.address).ok()?;
                    let login = kept
                        .login
                        .map(|login| Login::new(login.username, login.password))
                        .transpose()
                        .ok()?;
                    let session = Session::new(base, login).ok()?;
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

    /// Fails for an answer about who is asking and gives back any other.
    /// `about` names the command, for the log.
    ///
    /// The answer may come after the user has signed in afresh or out, and
    /// then says nothing about that: the error is not
    /// [`ProviderError::AuthExpired`] then, which whoever asked takes to be
    /// about the account signed in now.
    async fn look_at(&self, session: &Arc<Session>, about: &str, answer: Answer) -> Result<Answer> {
        match answer {
            Answer::Refused => match self.settle(session, Standing::Expired).await {
                // Also for the second of two requests refused at once.
                Standing::Expired => {
                    tracing::warn!(about, "the Lyrion server no longer accepts the sign-in");
                    Err(ProviderError::AuthExpired)
                }
                _ => {
                    tracing::debug!(
                        about,
                        "the Lyrion server refused a sign-in that is no longer used"
                    );
                    Err(ProviderError::Other(
                        "Your sign-in changed while the Lyrion server was being asked. Try again."
                            .into(),
                    ))
                }
            },
            answer => {
                match answer {
                    Answer::Closed => {
                        tracing::debug!(about, "the Lyrion server closed without an answer");
                    }
                    Answer::Strange(status) => {
                        let status = status.as_u16();
                        tracing::debug!(about, status, "an answer that is not the server's own");
                    }
                    Answer::Done(_) | Answer::Refused => {}
                }
                Ok(answer)
            }
        }
    }

    /// Asks the server something as `session` and gives the answer
    /// whatever it is, but for one about who is asking.
    async fn send(&self, session: &Arc<Session>, command: &[&str]) -> Result<Answer> {
        let answer = self.http.ask(session, command).await?;
        self.look_at(session, command.first().unwrap_or(&""), answer)
            .await
    }

    /// Asks the server for something it has to give.
    async fn ask(&self, session: &Arc<Session>, command: &[&str]) -> Result<Value> {
        match self.send(session, command).await? {
            Answer::Done(value) => Ok(value),
            other => Err(failure(&other)),
        }
    }

    /// Reads a list a part at a time, up to `most` rows. `command` is what
    /// comes before the numbers of a part and `rest` what comes after.
    async fn read(
        &self,
        session: &Arc<Session>,
        kind: Kind,
        command: &[&str],
        rest: &[&str],
        most: usize,
    ) -> Result<Vec<Row>> {
        let name = match (kind, command) {
            (Kind::Song, ["playlists", ..]) => "playlisttracks_loop",
            (Kind::Song, _) => "titles_loop",
            (Kind::Album, _) => "albums_loop",
            (Kind::Artist, _) => "artists_loop",
            (Kind::Playlist, _) => "playlists_loop",
        };
        let mut rows = Vec::new();
        while rows.len() < most {
            let size = PAGE.min(most - rows.len());
            let (from, how_many) = (rows.len().to_string(), size.to_string());
            let whole = [command, &[&from, &how_many], rest].concat();
            let answer = self.ask(session, &whole).await?;
            let got = Row::listed(kind, &answer, name);
            let last = got.len() < size;
            rows.extend(got);
            if last {
                break;
            }
        }
        if most >= MOST_OF_LIBRARY && rows.len() >= most {
            tracing::info!(read = rows.len(), "a Lyrion list may have been cut short");
        }
        rows.truncate(most);
        Ok(rows)
    }

    async fn songs<const N: usize>(
        &self,
        session: &Arc<Session>,
        of: [&str; N],
        most: usize,
    ) -> Result<Vec<Row>> {
        let rest = [&[SONG_FIELDS], &of[..]].concat();
        self.read(session, Kind::Song, &["titles"], &rest, most)
            .await
    }

    async fn albums<const N: usize>(
        &self,
        session: &Arc<Session>,
        of: [&str; N],
        most: usize,
    ) -> Result<Vec<Row>> {
        let rest = [&[ALBUM_FIELDS], &of[..]].concat();
        self.read(session, Kind::Album, &["albums"], &rest, most)
            .await
    }

    async fn artists<const N: usize>(
        &self,
        session: &Arc<Session>,
        of: [&str; N],
        most: usize,
    ) -> Result<Vec<Row>> {
        self.read(session, Kind::Artist, &["artists"], &of, most)
            .await
    }

    /// The server's playlists, whose names are what the user sees from
    /// then on.
    async fn playlists(&self, session: &Arc<Session>) -> Result<Vec<Row>> {
        let rows = self.fresh_playlists(session).await?;
        for row in &rows {
            if let (Some(number), Some(name)) = (row.number(), row.name()) {
                session.saw_playlist(number, &name);
            }
        }
        Ok(rows)
    }

    async fn fresh_playlists(&self, session: &Arc<Session>) -> Result<Vec<Row>> {
        self.read(
            session,
            Kind::Playlist,
            &["playlists"],
            &[PLAYLIST_FIELDS],
            MOST_OF_LIBRARY,
        )
        .await
    }

    /// Everything on a playlist in its order, what is not music of the
    /// server's included.
    async fn entries(&self, session: &Arc<Session>, number: u64) -> Result<Vec<Row>> {
        let of = format!("playlist_id:{number}");
        self.read(
            session,
            Kind::Song,
            &["playlists", "tracks"],
            &[SONG_FIELDS, &of],
            MOST_OF_PLAYLIST,
        )
        .await
    }

    /// The song an id is of.
    ///
    /// Nothing is asked about a song by its number before this has found
    /// it there: for the file of one it does not have, the server neither
    /// answers nor hangs up.
    async fn song(&self, session: &Arc<Session>, track: &TrackId) -> Result<Row> {
        let not_found = || ProviderError::NotFound(track.to_string());
        let id = self.song_id(track)?;
        let of = format!("track_id:{}", id.number);
        let rows = self.songs(session, [&of], 1).await?;
        rows.into_iter()
            .find(|row| row.is(&id))
            .ok_or_else(not_found)
    }

    fn song_id(&self, track: &TrackId) -> Result<SongId> {
        Some(track)
            .filter(|track| track.provider() == &self.id)
            .and_then(|track| SongId::read(track.raw()))
            .ok_or_else(|| ProviderError::NotFound(track.to_string()))
    }

    /// The server's own number for an item, if it is this provider's and
    /// of this kind.
    fn number(&self, kind: Kind, provider: &ProviderId, raw: &str) -> Result<u64> {
        (provider == &self.id)
            .then_some(raw)
            .and_then(|raw| kind.number(raw))
            .ok_or_else(|| ProviderError::NotFound(format!("{provider}:{raw}")))
    }

    /// The addresses of the songs among the favourites, in their order and
    /// each once. Folders are looked into; radio stations and whatever
    /// else can be a favourite are left out.
    async fn favourites(&self, session: &Arc<Session>) -> Result<Vec<String>> {
        let changes = session.changes();
        let mut songs = Vec::new();
        let mut folders = vec![String::new()];
        let mut opened = 0;
        while let Some(folder) = folders.pop() {
            opened += 1;
            if opened > MOST_FOLDERS || songs.len() >= MOST_OF_FAVOURITES {
                tracing::info!("the Lyrion favourites were not read to their end");
                break;
            }
            let of = format!("item_id:{folder}");
            let size = MOST_OF_FAVOURITES.to_string();
            let mut command = vec!["favorites", "items", "0", &size, "want_url:1"];
            if !folder.is_empty() {
                command.push(&of);
            }
            let answer = self.ask(session, &command).await?;
            let mut inside = Vec::new();
            for (place, row) in items::list(&answer, "loop_loop").iter().enumerate() {
                match items::text(row, "url") {
                    Some(url) if url.starts_with("file://") => songs.push(url),
                    Some(_) => {}
                    // The id the server gives with one holds only as long
                    // as the server likes; the places on the way do not
                    // change by themselves.
                    None if items::number(row, "hasitems") == Some(1) => {
                        inside.push(if folder.is_empty() {
                            place.to_string()
                        } else {
                            format!("{folder}.{place}")
                        });
                    }
                    None => {}
                }
            }
            folders.extend(inside.into_iter().rev());
        }
        let mut seen = HashSet::new();
        songs.retain(|url| seen.insert(url.clone()));
        songs.truncate(MOST_OF_FAVOURITES);
        session.set_favourites(seen, changes);
        Ok(songs)
    }

    /// Which songs are favourites, for marking the ones in a list. A
    /// server that cannot say has none.
    async fn marks(&self, session: &Arc<Session>) -> Result<HashSet<String>> {
        if let Some(known) = session.favourites(KNOWN_FOR) {
            return Ok(known);
        }
        let changes = session.changes();
        match self.favourites(session).await {
            Ok(songs) => Ok(songs.into_iter().collect()),
            Err(error @ (ProviderError::AuthExpired | ProviderError::Network(_))) => Err(error),
            Err(error) => {
                tracing::debug!(%error, "the Lyrion server did not list its favourites");
                session.set_favourites(HashSet::new(), changes);
                Ok(HashSet::new())
            }
        }
    }

    /// What the server has at each of these addresses, a few asked about
    /// at a time.
    async fn songs_at(&self, session: &Arc<Session>, urls: Vec<String>) -> Result<Vec<Row>> {
        let mut found: Vec<Option<Row>> = vec![None; urls.len()];
        let mut waiting = urls.into_iter().enumerate();
        let mut asking = JoinSet::new();
        loop {
            while asking.len() < AT_ONCE
                && let Some((place, url)) = waiting.next()
            {
                let (http, session) = (self.http.clone(), session.clone());
                asking.spawn(async move {
                    let of = format!("url:{url}");
                    let command = ["songinfo", "0", "100", SONG_FIELDS, &of];
                    (place, http.ask(&session, &command).await)
                });
            }
            let Some(done) = asking.join_next().await else {
                break;
            };
            let Ok((place, answer)) = done else {
                continue;
            };
            // One the server no longer has is left out.
            if let Answer::Done(answer) = self.look_at(session, "songinfo", answer?).await? {
                found[place] = Row::described(&answer);
            }
        }
        Ok(found.into_iter().flatten().collect())
    }

    /// What turns these rows into a page: their covers, fetched if need
    /// be, and which of them are favourites.
    async fn reader<'a>(
        &'a self,
        session: &Arc<Session>,
        rows: impl IntoIterator<Item = &'a Row>,
    ) -> Result<Reader<'a>> {
        let rows: Vec<&Row> = rows.into_iter().collect();
        let favourites = if rows.iter().any(|row| row.is_song()) {
            self.marks(session).await?
        } else {
            HashSet::new()
        };
        let (pictures, wanted) = Pictures::wanted(rows);
        let files = self.covers.at_hand(&self.http, session, wanted).await;
        Ok(Reader {
            provider: &self.id,
            pictures: pictures.at(files),
            favourites,
        })
    }

    /// Shelves for a page, the empty ones left out.
    async fn shelves(
        &self,
        session: &Arc<Session>,
        shelves: Vec<(&str, Vec<Row>)>,
    ) -> Result<Vec<Shelf>> {
        let reader = self
            .reader(session, shelves.iter().flat_map(|(_, rows)| rows))
            .await?;
        Ok(shelves
            .iter()
            .map(|(title, rows)| Shelf {
                title: (*title).to_owned(),
                items: reader.items(rows),
            })
            .filter(|shelf| !shelf.items.is_empty())
            .collect())
    }

    /// The number of a playlist that may be changed, as the server has it
    /// at this moment.
    ///
    /// What is deleted there is gone with its file, and a number can come
    /// to mean another playlist. So the playlist has to be one the server
    /// keeps itself, and to have the name the user last saw it under.
    async fn own_playlist(&self, session: &Arc<Session>, playlist: &PlaylistId) -> Result<u64> {
        let number = self.number(Kind::Playlist, playlist.provider(), playlist.raw())?;
        let rows = self.fresh_playlists(session).await?;
        let row = rows
            .iter()
            .find(|row| row.number() == Some(number))
            .ok_or_else(|| ProviderError::NotFound(playlist.to_string()))?;
        if !row.is_own_playlist() {
            return Err(ProviderError::Other(
                "This playlist comes from another service through the Lyrion server, which cannot \
                 change it."
                    .into(),
            ));
        }
        if session.seen_playlist(number) != row.name() {
            return Err(ProviderError::Other(
                "The playlists on the Lyrion server have changed. Look at them again first.".into(),
            ));
        }
        Ok(number)
    }

    /// The addresses of songs that are to go on a playlist, found before
    /// anything is changed.
    ///
    /// A part of a longer file is refused: putting one on a playlist makes
    /// the server read the whole file's tags over what it knew of the
    /// part, whose title, artists and length are then lost until it scans
    /// its library afresh.
    async fn to_add(&self, session: &Arc<Session>, tracks: &[TrackId]) -> Result<Vec<String>> {
        let ids: Vec<SongId> = tracks
            .iter()
            .map(|track| self.song_id(track))
            .collect::<Result<_>>()?;
        let mut urls = Vec::with_capacity(ids.len());
        for (track, _) in tracks.iter().zip(ids) {
            let row = self.song(session, track).await?;
            if row.is_part() {
                return Err(ProviderError::Other(format!(
                    "\u{201c}{}\u{201d} is a part of a longer file. A Lyrion server cannot put it \
                     on a playlist without losing what it knows about it.",
                    items::shown(&row.name().unwrap_or_default())
                )));
            }
            urls.extend(row.url().map(str::to_owned));
        }
        Ok(urls)
    }

    /// Adds songs to the end of a playlist. The server takes one at a time
    /// and passes over one that is on it already. It is given no title
    /// with the song: it would rename the song in its library.
    async fn add(&self, session: &Arc<Session>, playlist: u64, urls: &[String]) -> Result<()> {
        let to = format!("playlist_id:{playlist}");
        for url in urls {
            let song = format!("url:{url}");
            self.ask(session, &["playlists", "edit", "cmd:add", &to, &song])
                .await?;
        }
        Ok(())
    }

    /// Notes the name a playlist has come to have on the server and gives
    /// its row.
    async fn look_again(&self, session: &Arc<Session>, playlist: u64) -> Result<Row> {
        self.playlists(session)
            .await?
            .into_iter()
            .find(|row| row.number() == Some(playlist))
            .ok_or_else(|| {
                ProviderError::Incompatible("the playlist is not among the server's".into())
            })
    }
}

/// What an answer that is not the one wanted comes to.
fn failure(answer: &Answer) -> ProviderError {
    match answer {
        Answer::Closed => {
            ProviderError::Other("The Lyrion server could not do that. Its log may say why.".into())
        }
        Answer::Strange(StatusCode::FORBIDDEN) => ProviderError::Other(
            "The Lyrion server does not let this computer do that. Its security settings say who \
             may."
                .into(),
        ),
        Answer::Strange(status) => {
            let status = status.as_u16();
            ProviderError::Incompatible(format!("the Lyrion server answered with {status}"))
        }
        Answer::Refused => ProviderError::AuthExpired,
        Answer::Done(_) => ProviderError::Incompatible("the reply could not be read".into()),
    }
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

fn name_is_taken() -> ProviderError {
    ProviderError::Other(
        "The Lyrion server has a playlist of that name already. Give it another.".into(),
    )
}

/// What is searched for, as it goes to the server. For songs, a search
/// that begins with `sql=` is run as a piece of a question to the server's
/// own database, which is nothing anyone types here on purpose.
fn searched(text: &str) -> String {
    let text = text.replace(char::is_control, " ");
    let text = text.trim();
    match text.get(..4) {
        Some(start) if start.eq_ignore_ascii_case("sql=") => format!("sql {}", &text[4..]),
        _ => text.to_owned(),
    }
}

/// Who is signed in: the user name, or the server where it has none.
fn account(session: &Session) -> Account {
    let name = match &session.login {
        Some(login) => login.username.clone(),
        None => session.base.host_str().unwrap_or("Lyrion").to_owned(),
    };
    Account {
        name,
        avatar_url: None,
        premium: None,
    }
}

#[async_trait]
impl Provider for LyrionProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Lyrion Music Server"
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
            .with(Capability::Saving)
    }

    /// Finds the audio: the file the server has, whatever quality is asked
    /// for. The server could make it smaller, but only as it goes, and one
    /// cannot seek in that.
    ///
    /// That is what has to do for a song that is a part of a longer file:
    /// the server hands out the whole file and has no way to say where the
    /// part is, but what it makes an MP3 of is the part alone. It makes
    /// none of a file that is one already, so a part of an MP3 file cannot
    /// be played.
    ///
    /// The password, where the server has one, is in the headers and not
    /// in the address, which does not run out.
    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        let session = self.session().await?;
        let row = self.song(&session, track).await?;
        let known = self
            .bare_reader()
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(track.to_string()))?;
        let number = self.song_id(track)?.number.to_string();
        let codec = row.codec();
        let mut url = session.address_of(&["music", &number, "download"]);
        let (codec, bitrate) = if row.is_part() {
            if codec.as_deref() == Some("mp3") {
                return Err(ProviderError::Unplayable(
                    "This song is a part of a longer MP3 file, and the Lyrion server only hands \
                     out the whole of it."
                        .into(),
                ));
            }
            url = session.address_of(&["music", &number, PART_AS]);
            url.set_query(Some(&format!("bitrate={PART_BITRATE}")));
            (Some("mp3".to_owned()), None)
        } else {
            (codec, row.bitrate())
        };
        let header = session.header_for(&url);
        let own_server = address::own_server(&url);
        let mut stream = StreamDescriptor::from_url(url);
        stream.own_server = Some(own_server);
        stream
            .headers
            .extend(header.map(|header| ("Authorization".to_owned(), header)));
        stream.codec = codec;
        stream.bitrate_kbps = bitrate;
        stream.duration = known.duration;
        Ok(Playback::Stream(stream))
    }

    /// Saves the file the server has, and the track's cover. It is always
    /// the original, whatever quality is asked for.
    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<SavedFile> {
        let session = self.session().await?;
        let row = self.song(&session, &track.id).await?;
        if row.is_part() {
            return Err(ProviderError::Other(
                "This song is a part of a longer file on the Lyrion server, which cannot be saved \
                 by itself."
                    .into(),
            ));
        }
        let number = self.song_id(&track.id)?.number.to_string();
        let url = session.address_of(&["music", &number, "download"]);
        let mut incoming = self.http.open(&session, &url, self.limits.stall).await?;
        let status = incoming.status();
        // A part of the file, which nobody asked for, will not do either.
        if status != StatusCode::OK {
            let answer = api::answer_of(status)?;
            let answer = self.look_at(&session, "download", answer).await?;
            return Err(match answer {
                Answer::Strange(StatusCode::NOT_FOUND) => {
                    ProviderError::NotFound(track.id.to_string())
                }
                other => failure(&other),
            });
        }
        let begun = incoming.beginning().await?;
        let kind = incoming.kind();
        if save::is_document(&kind, &begun) {
            return Err(ProviderError::Incompatible(
                "the Lyrion server sent something other than the song".into(),
            ));
        }
        let audio = save::place(target, row.ending().as_deref(), &kind)?;
        let workplace = Workplace::new(target)?;
        workplace
            .take_in(&mut incoming, begun, self.limits.most)
            .await?;
        let (_, wanted) = Pictures::wanted([&row]);
        let cover = match wanted.into_iter().next() {
            Some(id) => self.covers.to_save(&self.http, &session, id).await,
            None => None,
        };
        workplace.finish(target, audio, cover).await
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
        match self.send(&session, api::STATUS).await {
            Ok(Answer::Done(status)) if api::is_lyrion(&status) => {
                let confirmed = Standing::SignedIn {
                    session: session.clone(),
                    confirmed: true,
                };
                self.settle(&session, confirmed).await;
            }
            Ok(_) => tracing::warn!("the Lyrion server did not check the saved sign-in"),
            // Noted already.
            Err(ProviderError::AuthExpired) => {}
            Err(error) => {
                tracing::warn!(%error, "could not check the saved Lyrion sign-in yet");
            }
        }
        self.standing().await.auth_state()
    }

    /// Looks for the server first, with nothing of the user's in hand. One
    /// that answers that has no password: what was typed beside the
    /// address is then for nobody, and is dropped here.
    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let Credentials::Server {
            address,
            username,
            password,
        } = credentials
        else {
            return Err(ProviderError::Other(
                "A Lyrion server is signed in to with its address, and with a user name and a \
                 password if it has them."
                    .into(),
            ));
        };
        let _changing = self.changing.lock().await;
        let found = self.http.find_server(&address).await?;
        let login = if found.asks {
            let username = username.trim();
            if username.is_empty() || password.is_empty() {
                return Err(ProviderError::Other(
                    "This Lyrion server asks for a user name and a password. Lyrion has no other \
                     kind of sign-in, so azmusic keeps the password itself, where it keeps its \
                     other sign-ins, and sends it to this server with every request."
                        .into(),
                ));
            }
            Some(Login::new(username.to_owned(), password)?)
        } else {
            drop((username, password));
            None
        };
        let session = Session::new(found.base, login)?;
        if session.login.is_some() {
            match self.http.ask(&session, api::STATUS).await? {
                Answer::Done(status) if api::is_lyrion(&status) => {}
                Answer::Refused => {
                    return Err(ProviderError::Other(
                        "The Lyrion server does not take this user name and password.".into(),
                    ));
                }
                _ => {
                    return Err(ProviderError::Other(
                        "There is no Lyrion server at that address.".into(),
                    ));
                }
            }
        }
        let account = account(&session);
        let kept = serde_json::to_string(&Kept {
            address: session.base.to_string(),
            login: session.login.as_ref().map(|login| KeptLogin {
                username: login.username.clone(),
                password: login.password.clone(),
            }),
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
            tracing::warn!(%error, "the Lyrion sign-in could not be kept for next time");
        }
        Ok(account)
    }

    /// Forgets the sign-in. There is nothing to tell the server, which
    /// made no session.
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

    /// Most servers ask nobody who they are, so both may be left empty;
    /// one that asks wants both. And the password is what is kept: the
    /// server gives nothing to keep in its place (see the crate's own
    /// words), which the user is told before they type one.
    fn server_sign_in(&self) -> ServerSignIn {
        ServerSignIn {
            user: Needed::Optional,
            password: Needed::Optional,
            password_kept: true,
        }
    }

    /// What [`Self::library`] answers: the favourites are the liked
    /// songs, and the server keeps no list of what was played.
    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Liked,
        ]
    }

    /// The two orders every version of the server has. What was played
    /// last or most is known only to newer ones, and an older one gives
    /// all albums by name when asked for that.
    async fn home(&self) -> Result<Page> {
        let session = self.session().await?;
        let (new, some) = tokio::try_join!(
            self.albums(&session, ["sort:new"], SHELF),
            self.albums(&session, ["sort:random"], SHELF),
        )?;
        let shelves = vec![("Recently added", new), ("From your albums", some)];
        Ok(Page {
            title: "Home".into(),
            shelves: self.shelves(&session, shelves).await?,
        })
    }

    /// Playlists are found by their titles among all there are, as the
    /// server's own search for them goes by whole words.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        if matches!(
            query.filter,
            Some(SearchFilter::Podcasts | SearchFilter::Episodes)
        ) {
            return Err(ProviderError::Unsupported(Capability::Podcasts));
        }
        let session = self.session().await?;
        let text = searched(&query.text);
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        let most = |filter, beside_others: usize| match query.filter {
            None => beside_others,
            Some(only) if only == filter => MANY,
            Some(_) => 0,
        };
        let of = format!("search:{text}");
        let lists = async {
            let most = most(SearchFilter::Playlists, 10);
            if most == 0 {
                return Ok(Vec::new());
            }
            let wanted = text.to_lowercase();
            let mut rows = self.playlists(&session).await?;
            rows.retain(|row| {
                row.name()
                    .is_some_and(|name| name.to_lowercase().contains(&wanted))
            });
            rows.truncate(most);
            Ok(rows)
        };
        // Nothing is asked where the most is nothing.
        let (songs, albums, artists, lists) = tokio::try_join!(
            self.songs(&session, [&of], most(SearchFilter::Tracks, SHELF)),
            self.albums(&session, [&of], most(SearchFilter::Albums, 10)),
            self.artists(&session, [&of], most(SearchFilter::Artists, 10)),
            lists,
        )?;
        let shelves = vec![
            ("Songs", songs),
            ("Albums", albums),
            ("Artists", artists),
            ("Playlists", lists),
        ];
        Ok(SearchResults {
            top: None,
            shelves: self.shelves(&session, shelves).await?,
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let session = self.session().await?;
        let row = self.song(&session, id).await?;
        self.reader(&session, [&row])
            .await?
            .track(&row)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let session = self.session().await?;
        let number = self.number(Kind::Album, id.provider(), id.raw())?;
        let of = format!("album_id:{number}");
        let (albums, songs) = tokio::try_join!(
            self.albums(&session, [&of], 1),
            self.songs(&session, [&of, "sort:tracknum"], MOST_OF_LIBRARY),
        )?;
        let not_found = || ProviderError::NotFound(id.to_string());
        let row = albums
            .iter()
            .find(|row| row.number() == Some(number))
            .ok_or_else(not_found)?;
        // The album's own first, which its songs then share.
        let reader = self
            .reader(&session, std::iter::once(row).chain(&songs))
            .await?;
        let album = reader.album(row).ok_or_else(not_found)?;
        Ok((album, reader.tracks(&songs)))
    }

    /// The albums an artist is on, of others too, oldest first, and some
    /// of the songs by their titles: the server has no order that would
    /// make them the best known ones.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let session = self.session().await?;
        let number = self.number(Kind::Artist, id.provider(), id.raw())?;
        let of = format!("artist_id:{number}");
        let (artists, songs, albums) = tokio::try_join!(
            self.artists(&session, [&of], 1),
            self.songs(&session, [&of, "sort:title"], SHELF),
            self.albums(&session, [&of, "sort:yearalbum"], MOST_OF_LIBRARY),
        )?;
        let not_found = || ProviderError::NotFound(id.to_string());
        let artist = artists
            .iter()
            .find(|row| row.number() == Some(number))
            .and_then(|row| self.bare_reader().artist(row))
            .ok_or_else(not_found)?;
        let shelves = vec![("Songs", songs), ("Albums", albums)];
        let page = Page {
            title: artist.name.clone(),
            shelves: self.shelves(&session, shelves).await?,
        };
        Ok((artist, page))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        let session = self.session().await?;
        let number = self.number(Kind::Playlist, id.provider(), id.raw())?;
        let (lists, songs) =
            tokio::try_join!(self.playlists(&session), self.entries(&session, number))?;
        let reader = self.reader(&session, &songs).await?;
        let mut playlist = lists
            .iter()
            .find(|row| row.number() == Some(number))
            .and_then(|row| reader.playlist(row))
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let tracks = reader.tracks(&songs);
        playlist.track_count = u32::try_from(tracks.len()).ok();
        Ok((playlist, tracks))
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        // Signed out comes first: it is what the caller can do something
        // about.
        let session = self.session().await?;
        let rows = match section {
            LibrarySection::Playlists => self.playlists(&session).await?,
            LibrarySection::Tracks => self.songs(&session, [], MOST_OF_LIBRARY).await?,
            LibrarySection::Albums => self.albums(&session, ["sort:new"], MOST_OF_LIBRARY).await?,
            LibrarySection::Artists => self.artists(&session, [], MOST_OF_LIBRARY).await?,
            LibrarySection::Liked => {
                let songs = self.favourites(&session).await?;
                self.songs_at(&session, songs).await?
            }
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
        Ok(self.reader(&session, &rows).await?.items(&rows))
    }

    /// A favourite is a like. The server has no dislike, so one takes the
    /// like back and is not itself remembered. A song can be among the
    /// favourites more than once, and goes from everywhere it is.
    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        let session = self.session().await?;
        let row = self.song(&session, track).await?;
        let not_found = || ProviderError::NotFound(track.to_string());
        let url = row.url().ok_or_else(not_found)?;
        let title = format!("title:{}", row.name().ok_or_else(not_found)?);
        let song = format!("url:{url}");
        let _editing = self.editing.lock().await;
        let is_one = async || {
            let answer = self.ask(&session, &["favorites", "exists", url]).await?;
            items::number(&answer, "exists")
                .map(|exists| exists > 0)
                .ok_or_else(|| ProviderError::Incompatible("the reply could not be read".into()))
        };
        if status == LikeStatus::Liked {
            if !is_one().await? {
                let add = ["favorites", "add", &song, &title, "type:audio"];
                self.ask(&session, &add).await?;
            }
            session.set_favourite(url, true);
            return Ok(());
        }
        for _ in 0..MOST_TIMES {
            if !is_one().await? {
                session.set_favourite(url, false);
                return Ok(());
            }
            self.ask(&session, &["favorites", "delete", &song]).await?;
        }
        Err(ProviderError::Other(
            "The Lyrion server still has the song among its favourites.".into(),
        ))
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let session = self.session().await?;
        let _editing = self.editing.lock().await;
        let number = self.own_playlist(&session, playlist).await?;
        let urls = self.to_add(&session, tracks).await?;
        self.add(&session, number, &urls).await
    }

    /// The server removes places on a playlist, not songs, so the playlist
    /// is read to find where the songs are. A song that is on it twice
    /// goes from both, the last place first, or the ones after it would
    /// have moved.
    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let session = self.session().await?;
        let songs: Vec<SongId> = tracks
            .iter()
            .map(|track| self.song_id(track))
            .collect::<Result<_>>()?;
        let _editing = self.editing.lock().await;
        let number = self.own_playlist(&session, playlist).await?;
        let entries = self.entries(&session, number).await?;
        let list = format!("playlist_id:{number}");
        for (place, _) in entries
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, entry)| songs.iter().any(|song| entry.is(song)))
        {
            let place = format!("index:{place}");
            self.ask(
                &session,
                &["playlists", "edit", "cmd:delete", &list, &place],
            )
            .await?;
        }
        Ok(())
    }

    /// The server keeps a playlist's name and songs and nothing else, and
    /// everyone who uses the server sees it. It changes a name that cannot
    /// be a file's, so what the playlist is called is read back.
    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        let session = self.session().await?;
        let title = title_of(&new.title)?;
        let _editing = self.editing.lock().await;
        let urls = self.to_add(&session, &new.tracks).await?;
        let name = format!("name:{title}");
        let answer = match self.send(&session, &["playlists", "new", &name]).await? {
            Answer::Done(answer) => answer,
            Answer::Closed => {
                return Err(ProviderError::Other(
                    "The Lyrion server could not make the playlist. It needs a folder for \
                     playlists, which its own settings name."
                        .into(),
                ));
            }
            other => return Err(failure(&other)),
        };
        let Some(number) = items::number(&answer, "playlist_id") else {
            // It has one of that name, which it leaves alone.
            return Err(if answer.get("overwritten_playlist_id").is_some() {
                name_is_taken()
            } else {
                ProviderError::Incompatible(
                    "the server did not say whether it made the playlist".into(),
                )
            });
        };
        if !new.description.trim().is_empty() {
            tracing::debug!("a Lyrion playlist has no place for a description");
        }
        self.add(&session, number, &urls).await?;
        let row = self.look_again(&session, number).await?;
        let mut playlist = self
            .bare_reader()
            .playlist(&row)
            .ok_or_else(|| ProviderError::Incompatible("the new playlist has no name".into()))?;
        playlist.track_count = u32::try_from(urls.iter().collect::<HashSet<_>>().len()).ok();
        Ok(playlist)
    }

    /// Gives a playlist another name. Told to give one the name of
    /// another, the server deletes that other without a word, so it is
    /// asked first whether there is one.
    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let session = self.session().await?;
        let title = title.map(title_of).transpose()?;
        let Some(title) = title else {
            return match description {
                Some(words) if !words.trim().is_empty() => Err(ProviderError::Other(
                    "A Lyrion server has no place for a playlist's description.".into(),
                )),
                _ => Ok(()),
            };
        };
        let _editing = self.editing.lock().await;
        let number = self.own_playlist(&session, playlist).await?;
        let list = format!("playlist_id:{number}");
        let name = format!("newname:{title}");
        let command = ["playlists", "rename", &list, &name];
        let first = [&command[..], &["dry_run:1"]].concat();
        let answer = self.ask(&session, &first).await?;
        if let Some(taken) = answer.get("overwritten_playlist_id")
            && items::number(&answer, "overwritten_playlist_id") != Some(number)
            && !taken.is_null()
        {
            return Err(name_is_taken());
        }
        self.ask(&session, &command).await?;
        self.look_again(&session, number).await?;
        Ok(())
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let session = self.session().await?;
        let _editing = self.editing.lock().await;
        let number = self.own_playlist(&session, playlist).await?;
        let list = format!("playlist_id:{number}");
        self.ask(&session, &["playlists", "delete", &list]).await?;
        Ok(())
    }

    /// The words in the song's own tags. The server asks nobody else for
    /// any.
    async fn lyrics(&self, track: &TrackId) -> Result<Option<Lyrics>> {
        let session = self.session().await?;
        let id = self.song_id(track)?;
        let of = format!("track_id:{}", id.number);
        let answer = self
            .ask(&session, &["songinfo", "0", "100", SONG_AND_WORDS, &of])
            .await?;
        let row = Row::described(&answer)
            .filter(|row| row.is(&id))
            .ok_or_else(|| ProviderError::NotFound(track.to_string()))?;
        Ok(items::text(&row.value, "lyrics").and_then(|words| items::lyrics(&words)))
    }
}

impl LyrionProvider {
    /// A reader for what is wanted without a cover or a like.
    fn bare_reader(&self) -> Reader<'_> {
        Reader {
            provider: &self.id,
            pictures: Pictures::default(),
            favourites: HashSet::new(),
        }
    }
}
