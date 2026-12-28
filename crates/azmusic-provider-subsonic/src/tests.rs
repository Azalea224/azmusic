// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for a Subsonic server.
//!
//! The stand-in answers in the shapes of the published descriptions of the
//! Subsonic API and OpenSubsonic. The people and the music are made up. It
//! holds the provider to the rules a real server has: a request without
//! the right token is refused, with the HTTP status of a success, and
//! lists come in the parts asked for.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_model::{Artwork, LyricsBody, SearchFilter};
use azmusic_provider::testkit::{check_account, check_members_only};
use azmusic_provider::{MemorySecrets, OwnServer, SecretError};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use super::*;

const PASSWORD: &str = "correct horse";
const KELP: &str = "so-1";
const ALBUM: &str = "al-1";
const ARTIST: &str = "ar-1";
const THEIRS: &str = "pl-theirs";
const MIXED: &str = "pl-mixed";
/// Enough of a picture to be taken for one.
const PICTURE: &[u8] = b"\xff\xd8\xff\xe0 a made-up cover";

/// A folder of a test's own, gone when the test is.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-subsonic-{}-{made}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).expect("a scratch folder");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Something a server says that no error may repeat.
const SERVERS_WORDS: &str = "mind the gap";

/// What the server sends for a song's file, as it goes over the line.
#[derive(Clone)]
struct Raw {
    /// The status line and the headers, each with its line's end.
    head: String,
    body: Vec<u8>,
    /// Whether it sends that and then neither more nor the end.
    hangs: bool,
}

impl Raw {
    fn new(status: u16, kind: &str, length: usize, body: &[u8]) -> Self {
        Self {
            head: format!(
                "HTTP/1.1 {status} Whatever\r\nContent-Type: {kind}\r\n\
                 Content-Length: {length}\r\nConnection: close\r\n"
            ),
            body: body.to_vec(),
            hangs: false,
        }
    }

    /// The song, as a server sends it.
    fn song() -> Self {
        let song = song();
        Self::new(200, "audio/x-flac", song.len(), &song)
    }

    /// The first of a song, and then nothing.
    fn that_hangs() -> Self {
        let song = song();
        Self {
            hangs: true,
            ..Self::new(200, "audio/flac", song.len(), &song[..song.len() / 2])
        }
    }

    async fn send(&self, stream: &mut TcpStream) -> std::io::Result<()> {
        stream.write_all(self.head.as_bytes()).await?;
        stream.write_all(b"\r\n").await?;
        stream.write_all(&self.body).await?;
        if self.hangs {
            std::future::pending::<()>().await;
        }
        stream.shutdown().await
    }
}

/// Something that begins like a song and is too long to come in one piece.
fn song() -> Vec<u8> {
    let sound = (0..700_000_u32).map(|at| (at % 251) as u8);
    b"fLaC".iter().copied().chain(sound).collect()
}

/// One request the stand-in was sent.
#[derive(Debug, Clone)]
struct Seen {
    endpoint: String,
    query: Vec<(String, String)>,
    target: String,
}

impl Seen {
    fn get(&self, name: &str) -> Option<&str> {
        let mut values = self.query.iter().filter(|(known, _)| known == name);
        values.next().map(|(_, value)| value.as_str())
    }

    fn all(&self, name: &str) -> Vec<String> {
        let values = self.query.iter().filter(|(known, _)| known == name);
        values.map(|(_, value)| value.clone()).collect()
    }

    fn number(&self, name: &str) -> usize {
        self.get(name)
            .and_then(|text| text.parse().ok())
            .unwrap_or_else(|| panic!("{} is asked for with {name}", self.endpoint))
    }
}

struct List {
    name: String,
    comment: String,
    owner: String,
    public: bool,
    songs: Vec<String>,
}

/// An answer the server holds back until it is told to give it.
#[derive(Default)]
struct Held {
    /// The request is there.
    asked: Notify,
    /// It may be answered now.
    answer: Notify,
}

/// The server's side of things.
struct World {
    /// Whether it has the OpenSubsonic additions.
    open: bool,
    /// Whether it treats playlists as Ampache 8.5.0 was seen to.
    ampache: bool,
    version: String,
    password: String,
    /// What it says to anyone who signs in, if not whether they may.
    refusal: Option<u64>,
    /// Endpoints it does not have.
    lacks: BTreeSet<String>,
    /// How many songs, and albums, the library holds.
    songs: usize,
    stars: BTreeSet<String>,
    playlists: BTreeMap<String, List>,
    made: usize,
    played: Vec<String>,
    /// Whether it answers a play it has counted with nothing in the
    /// envelope's place, as Funkwhale 2.0.18 does.
    says_nothing: bool,
    /// The status its covers come with. Nothing for one that never comes.
    cover_status: u16,
    /// The covers that never come whatever the others do.
    stuck: BTreeSet<String>,
    /// The number of the error it answers a cover with instead.
    cover_error: Option<u64>,
    /// What comes for a cover.
    cover: &'static [u8],
    /// What comes for a song's file.
    sends: Raw,
    /// The endpoint whose next request waits, and what it waits for.
    holds: Option<(String, Arc<Held>)>,
    seen: Vec<Seen>,
}

/// A stand-in server, which goes with the test's runtime.
struct Server {
    address: String,
    world: Arc<Mutex<World>>,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let list = |name: &str, owner: &str, songs: &[&str]| List {
            name: name.into(),
            comment: String::new(),
            owner: owner.into(),
            public: true,
            songs: songs.iter().map(|song| (*song).to_owned()).collect(),
        };
        let world = Arc::new(Mutex::new(World {
            open: true,
            ampache: false,
            version: "1.16.1".into(),
            password: PASSWORD.into(),
            refusal: None,
            lacks: BTreeSet::new(),
            songs: 3,
            stars: BTreeSet::new(),
            playlists: BTreeMap::from([
                (
                    THEIRS.to_owned(),
                    list("A stranger's list", "wren", &[KELP]),
                ),
                (
                    MIXED.to_owned(),
                    list("A mixed bag", "robin", &[KELP, "film", "so-2", KELP]),
                ),
            ]),
            made: 0,
            played: Vec::new(),
            says_nothing: false,
            cover_status: 200,
            stuck: BTreeSet::new(),
            cover_error: None,
            cover: PICTURE,
            sends: Raw::song(),
            holds: None,
            seen: Vec::new(),
        }));
        let served = world.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let world = served.clone();
                tokio::spawn(async move {
                    let _ = serve(stream, &world).await;
                });
            }
        });
        Self { address, world }
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("no test panicked holding it")
    }

    fn credentials(&self) -> Credentials {
        credentials(&self.address, PASSWORD)
    }

    /// Holds back the answer to the next request to an endpoint.
    fn hold(&self, endpoint: &str) -> Arc<Held> {
        let held = Arc::new(Held::default());
        self.world().holds = Some((endpoint.to_owned(), held.clone()));
        held
    }

    /// The requests for an endpoint since the last time any were taken.
    fn take(&self, endpoint: &str) -> Vec<Seen> {
        std::mem::take(&mut self.world().seen)
            .into_iter()
            .filter(|seen| seen.endpoint == endpoint)
            .collect()
    }
}

fn credentials(address: &str, password: &str) -> Credentials {
    Credentials::Server {
        address: address.into(),
        username: " robin ".into(),
        password: password.into(),
    }
}

/// Reads one request and gives its target. `None` for what is not HTTP:
/// someone is trying https, which these servers do not speak.
async fn target_of(stream: &mut TcpStream) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    while !bytes.windows(4).any(|four| four == b"\r\n\r\n") {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        bytes.extend_from_slice(&chunk[..got]);
        if got == 0 || bytes[0] == 0x16 {
            return Ok(None);
        }
    }
    let head = String::from_utf8_lossy(&bytes).into_owned();
    Ok(head.split(' ').nth(1).map(str::to_owned))
}

async fn serve(mut stream: TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let Some(target) = target_of(&mut stream).await? else {
        return Ok(());
    };
    // Where it was before it moved.
    if let Some(now) = target.strip_prefix("/old/") {
        let reply = format!(
            "HTTP/1.1 307 Moved\r\nLocation: /{now}\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
        );
        stream.write_all(reply.as_bytes()).await?;
        return stream.shutdown().await;
    }
    let url = Url::parse(&format!("http://stand-in{target}")).expect("a request has a target");
    let endpoint = url
        .path()
        .strip_prefix("/rest/")
        .and_then(|rest| rest.strip_suffix(".view"));
    let mut raw = None;
    let (status, body) = match endpoint {
        Some(endpoint) => {
            let seen = Seen {
                endpoint: endpoint.to_owned(),
                query: url.query_pairs().into_owned().collect(),
                target,
            };
            let held = {
                let mut world = world.lock().expect("no test panicked holding it");
                world.seen.push(seen.clone());
                world
                    .holds
                    .take_if(|(endpoint, _)| *endpoint == seen.endpoint)
            };
            if let Some((_, held)) = held {
                held.asked.notify_one();
                held.answer.notified().await;
            }
            let mut world = world.lock().expect("no test panicked holding it");
            if seen.endpoint == api::DOWNLOAD && world.check(&seen).is_ok() {
                raw = Some(world.sends.clone());
            }
            world.answer(&seen)
        }
        None => (404, b"<html>Nothing here</html>".to_vec()),
    };
    if let Some(raw) = raw {
        return raw.send(&mut stream).await;
    }
    let head = format!(
        "HTTP/1.1 {status} Whatever\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if status == 0 {
        std::future::pending::<()>().await;
    }
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

/// What an endpoint gives: what goes inside the envelope, or an error's
/// number.
type Given = Result<Value, u64>;

impl World {
    fn answer(&mut self, seen: &Seen) -> (u16, Vec<u8>) {
        assert_eq!(seen.get("c"), Some("azmusic"));
        assert_eq!(seen.get("v"), Some("1.16.1"));
        assert_eq!(seen.get("f"), Some("json"));
        assert_eq!(seen.get("p"), None, "a password is never sent");
        if self.lacks.contains(&seen.endpoint) {
            return (404, b"404 page not found".to_vec());
        }
        let given = self.check(seen).and_then(|()| {
            if seen.endpoint == "getCoverArt" {
                self.cover_error.map_or(Ok(Value::Null), Err)
            } else {
                self.give(seen)
            }
        });
        if given.is_ok() && seen.endpoint == "getCoverArt" && seen.get("id") != Some("no-such") {
            let is_stuck = seen.get("id").is_some_and(|id| self.stuck.contains(id));
            let status = if is_stuck { 0 } else { self.cover_status };
            return (status, self.cover.to_vec());
        }
        if self.says_nothing && given.is_ok() && seen.endpoint == "scrobble" {
            return (200, b"{}".to_vec());
        }
        let mut inside = json!({ "status": "ok", "version": self.version });
        if self.open {
            inside["type"] = json!("stand-in");
            inside["openSubsonic"] = json!(true);
        }
        if self.ampache {
            inside["type"] = json!("ampache");
        }
        match given {
            Ok(Value::Object(fields)) => {
                for (name, value) in fields {
                    inside[name] = value;
                }
            }
            Ok(_) => {}
            Err(code) => {
                inside["status"] = json!("failed");
                // Some do repeat what they were asked.
                let words = format!("refused: {}", seen.target);
                inside["error"] = json!({ "code": code, "message": words });
            }
        }
        let whole = json!({ "subsonic-response": inside });
        (200, whole.to_string().into_bytes())
    }

    /// Whether a request is signed in, as a server finds out.
    fn check(&self, seen: &Seen) -> Result<(), u64> {
        let (Some(user), Some(token), Some(salt)) = (seen.get("u"), seen.get("t"), seen.get("s"))
        else {
            return Err(10);
        };
        if let Some(code) = self.refusal {
            return Err(code);
        }
        assert!(salt.len() >= 6, "the API asks for that much");
        let right = api::token(&self.password, salt).expect("MD5 works");
        if user == "robin" && token == right {
            Ok(())
        } else {
            Err(40)
        }
    }

    fn song(&self, id: &str) -> Option<Value> {
        if id == "film" {
            return Some(json!({ "id": id, "title": "A film", "isVideo": true }));
        }
        let number: usize = id.strip_prefix("so-")?.parse().ok()?;
        if number == 0 || number > self.songs {
            return None;
        }
        let title = if id == KELP {
            "Kelp Garden".to_owned()
        } else {
            format!("Tide Table {number}")
        };
        let mut song = json!({
            "id": id, "parent": ALBUM, "isDir": false, "isVideo": false, "type": "music",
            "title": title, "album": "Low Tide", "albumId": ALBUM,
            "artist": "The Paper Boats", "artistId": ARTIST,
            "coverArt": format!("mf-{number}"), "duration": 180, "bitRate": 900,
            "track": number, "year": 2019, "suffix": "flac", "contentType": "audio/flac",
        });
        if self.stars.contains(id) {
            song["starred"] = json!("2026-12-24T10:00:00Z");
        }
        Some(song)
    }

    fn album(number: usize) -> Value {
        json!({
            "id": format!("al-{number}"), "name": "Low Tide", "artist": "The Paper Boats",
            "artistId": ARTIST, "coverArt": format!("cover-{number}"), "songCount": 3,
            "duration": 540, "created": "2026-01-01T00:00:00Z", "year": 2019,
        })
    }

    fn artist() -> Value {
        json!({ "id": ARTIST, "name": "The Paper Boats", "albumCount": 1 })
    }

    fn all_songs(&self) -> Vec<Value> {
        (1..=self.songs)
            .filter_map(|number| self.song(&format!("so-{number}")))
            .collect()
    }

    fn list(&self, id: &str, entries: bool) -> Result<Value, u64> {
        let list = self.playlists.get(id).ok_or(70_u64)?;
        let mut value = json!({
            "id": id, "name": list.name, "comment": list.comment, "owner": list.owner,
            "public": list.public, "songCount": list.songs.len(), "duration": 0,
        });
        if self.ampache {
            value["readonly"] = json!(list.owner == "robin");
        }
        if entries {
            value["entry"] = list.songs.iter().filter_map(|id| self.song(id)).collect();
        }
        Ok(value)
    }

    fn give(&mut self, seen: &Seen) -> Given {
        let id = seen.get("id").unwrap_or_default();
        match seen.endpoint.as_str() {
            "ping" => Ok(json!({})),
            "getOpenSubsonicExtensions" if self.open => Ok(json!({ "openSubsonicExtensions": [
                { "name": "songLyrics", "versions": [1] },
            ] })),
            "getAlbumList2" => {
                let (size, offset) = (seen.number("size"), seen.number("offset"));
                assert!(size <= 500, "the most the API gives");
                let order = seen.get("type").expect("an order");
                assert!(["newest", "recent", "frequent", "random"].contains(&order));
                let played = order == "newest" || order == "random" || !self.played.is_empty();
                let albums: Vec<Value> = (1..=if played { self.songs } else { 0 })
                    .skip(offset)
                    .take(size)
                    .map(Self::album)
                    .collect();
                Ok(json!({ "albumList2": { "album": albums } }))
            }
            "search3" => {
                let text = seen.get("query").expect("a query").to_lowercase();
                if text.is_empty() && !self.open {
                    return Ok(json!({ "searchResult3": {} }));
                }
                let found = |items: Vec<Value>, most: &str, from: &str| -> Vec<Value> {
                    let most = seen.number(most);
                    let from = seen.get(from).and_then(|n| n.parse().ok()).unwrap_or(0);
                    let named = |item: &Value| {
                        let name = item.get("title").or(item.get("name"));
                        let name = name.and_then(Value::as_str).unwrap_or_default();
                        name.to_lowercase().contains(&text)
                    };
                    let items = items.into_iter().filter(named);
                    items.skip(from).take(most).collect()
                };
                Ok(json!({ "searchResult3": {
                    "song": found(self.all_songs(), "songCount", "songOffset"),
                    "album": found(vec![Self::album(1)], "albumCount", "albumOffset"),
                    "artist": found(vec![Self::artist()], "artistCount", "artistOffset"),
                } }))
            }
            "getSong" => Ok(json!({ "song": self.song(id).ok_or(70_u64)? })),
            "getAlbum" => {
                if id != ALBUM {
                    return Err(70);
                }
                let mut album = Self::album(1);
                album["song"] = json!(self.all_songs());
                Ok(json!({ "album": album }))
            }
            "getArtists" => Ok(json!({ "artists": { "ignoredArticles": "The", "index": [
                { "name": "P", "artist": [Self::artist()] },
            ] } })),
            "getArtist" => {
                if id != ARTIST {
                    return Err(70);
                }
                let mut artist = Self::artist();
                // One, without its brackets, as some servers write it.
                artist["album"] = Self::album(1);
                Ok(json!({ "artist": artist }))
            }
            "getTopSongs" => {
                assert_eq!(seen.get("artist"), Some("The Paper Boats"));
                Ok(json!({ "topSongs": { "song": self.all_songs() } }))
            }
            "getStarred2" => {
                let songs: Vec<Value> = self.stars.iter().filter_map(|id| self.song(id)).collect();
                Ok(json!({ "starred2": { "song": songs, "album": [Self::album(1)] } }))
            }
            "star" => {
                self.stars.insert(id.to_owned());
                Ok(json!({}))
            }
            "unstar" => {
                self.stars.remove(id);
                Ok(json!({}))
            }
            "scrobble" => {
                assert_eq!(seen.get("submission"), Some("true"));
                self.played.push(id.to_owned());
                Ok(json!({}))
            }
            "getLyricsBySongId" if self.open => {
                let sheets = if id == KELP {
                    json!([{ "lang": "und", "synced": true, "line": [
                        { "start": 1000, "value": "A made-up line" },
                        { "start": 2500, "value": "And another" },
                    ] }])
                } else {
                    json!([])
                };
                Ok(json!({ "lyricsList": { "structuredLyrics": sheets } }))
            }
            "getLyrics" => Ok(json!({ "lyrics": {
                "artist": seen.get("artist"), "title": "Kelp Garden", "value": "A made-up line",
            } })),
            "getSimilarSongs" => Ok(json!({ "similarSongs": { "song": self.all_songs() } })),
            "getSimilarSongs2" => {
                assert_eq!(id, ARTIST);
                Ok(json!({ "similarSongs2": { "song": self.all_songs() } }))
            }
            "getPlaylists" => {
                let lists: Vec<Value> = self
                    .playlists
                    .keys()
                    .filter_map(|id| self.list(id, false).ok())
                    .collect();
                Ok(json!({ "playlists": { "playlist": lists } }))
            }
            "getPlaylist" => Ok(json!({ "playlist": self.list(id, true)? })),
            "createPlaylist" => {
                self.made += 1;
                let id = format!("pl-{}", self.made);
                let list = List {
                    name: seen.get("name").expect("a name").to_owned(),
                    comment: String::new(),
                    owner: "robin".into(),
                    public: self.ampache,
                    songs: seen.all("songId"),
                };
                self.playlists.insert(id.clone(), list);
                Ok(json!({ "playlist": self.list(&id, true)? }))
            }
            "updatePlaylist" | "deletePlaylist" => {
                let id = seen.get("playlistId").unwrap_or(id).to_owned();
                let ampache = self.ampache;
                let list = self.playlists.get_mut(&id).ok_or(70_u64)?;
                if list.owner != "robin" {
                    return Err(50);
                }
                if seen.endpoint == "deletePlaylist" {
                    self.playlists.remove(&id);
                    return Ok(json!({}));
                }
                // One at a time, each a place on the list as it has become:
                // the reading of the API that is easiest to get wrong.
                for place in seen.all("songIndexToRemove") {
                    if ampache && place == "0" {
                        continue;
                    }
                    list.songs.remove(place.parse().expect("a place"));
                }
                list.songs.extend(seen.all("songIdToAdd"));
                if let Some(name) = seen.get("name") {
                    list.name = name.to_owned();
                }
                if let Some(comment) = seen.get("comment") {
                    list.comment = comment.to_owned();
                }
                if let Some(public) = seen.get("public") {
                    list.public = public == "true";
                } else if ampache {
                    list.public = false;
                }
                Ok(json!({}))
            }
            // As a server does for what it has never heard of.
            _ => Err(0),
        }
    }
}

/// A provider with a cache folder, which goes when the last is dropped.
struct Ours {
    provider: SubsonicProvider,
    secrets: Arc<MemorySecrets>,
    scratch: Scratch,
}

impl std::ops::Deref for Ours {
    type Target = SubsonicProvider;

    fn deref(&self) -> &SubsonicProvider {
        &self.provider
    }
}

fn ours() -> Ours {
    let secrets = Arc::new(MemorySecrets::new());
    let scratch = Scratch::new();
    let provider = SubsonicProvider::new(secrets.clone(), Some(scratch.path().join("subsonic")))
        .expect("a provider");
    Ours {
        provider,
        secrets,
        scratch,
    }
}

async fn signed_in(server: &Server) -> Ours {
    let ours = ours();
    ours.sign_in(server.credentials())
        .await
        .expect("it signs in");
    ours
}

fn id<T: std::str::FromStr>(raw: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    format!("subsonic:{raw}").parse().expect("an id")
}

async fn kept(secrets: &MemorySecrets) -> Value {
    let text = secrets.load(PROVIDER_ID).await.expect("it loads");
    serde_json::from_str(&text.expect("something is kept")).expect("JSON")
}

async fn stream(provider: &SubsonicProvider, quality: AudioQuality) -> StreamDescriptor {
    let options = ResolveOptions {
        quality,
        ..ResolveOptions::default()
    };
    match provider.playback(&id(KELP), &options).await {
        Ok(Playback::Stream(stream)) => stream,
        other => panic!("expected a stream, got {other:?}"),
    }
}

#[tokio::test]
async fn follows_the_rules_for_a_service_with_members_only() {
    let server = Server::start().await;
    let ours = ours();
    check_members_only(&ours.provider, server.credentials(), &id(KELP)).await;
    check_account(&ours.provider, server.credentials(), &id(KELP)).await;
}

#[tokio::test]
async fn follows_them_on_a_server_without_the_additions() {
    let server = Server::start().await;
    server.world().open = false;
    let ours = ours();
    check_members_only(&ours.provider, server.credentials(), &id(KELP)).await;

    // All but one part of the library: it cannot list every song, and
    // says so instead of showing none.
    ours.sign_in(server.credentials()).await.expect("signed in");
    let error = ours.library(LibrarySection::Tracks).await;
    let error = error.expect_err("it cannot").to_string();
    assert!(error.contains("cannot list all"), "{error}");
    for section in [LibrarySection::Albums, LibrarySection::Artists] {
        assert!(!ours.library(section).await.expect("opens").is_empty());
    }
}

#[tokio::test]
async fn signing_in_keeps_one_salt_and_token_and_not_the_password() {
    let server = Server::start().await;
    let ours = ours();
    let account = ours.sign_in(server.credentials()).await.expect("signed in");
    assert_eq!(account.name, "robin");
    let first = kept(&ours.secrets).await;
    assert!(!first.to_string().contains(PASSWORD));
    let fields: Vec<&String> = first.as_object().expect("fields").keys().collect();
    assert_eq!(fields, ["address", "salt", "token", "username"]);
    let salt = first["salt"].as_str().expect("a salt");
    assert_eq!(first["token"], api::token(PASSWORD, salt).expect("MD5"));

    // The next run takes it up, and asks the server once whether it holds.
    server.world().seen.clear();
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    for _ in 0..3 {
        assert_eq!(
            next.auth_state().await,
            AuthState::SignedIn(account.clone())
        );
    }
    let pings = server.take("ping");
    assert_eq!((pings.len(), pings[0].get("s")), (1, Some(salt)));

    // Signing in again makes another pair.
    next.sign_in(server.credentials()).await.expect("signed in");
    assert_ne!(kept(&ours.secrets).await["salt"], first["salt"]);

    next.sign_out().await.expect("it signs out");
    assert_eq!(next.auth_state().await, AuthState::SignedOut);
    assert_eq!(ours.secrets.load(PROVIDER_ID).await, Ok(None));
}

#[tokio::test]
async fn a_refused_sign_in_says_why_and_keeps_nothing() {
    let server = Server::start().await;
    let ours = ours();
    let refused = async |password: &str| {
        let given = credentials(&server.address, password);
        let error = ours.sign_in(given).await.expect_err("refused").to_string();
        assert!(!error.contains(password), "{error}");
        assert_eq!(ours.auth_state().await, AuthState::SignedOut);
        assert_eq!(ours.secrets.load(PROVIDER_ID).await, Ok(None));
        error
    };
    assert!(refused("hunter2").await.contains("user name and password"));
    // Only the password itself would do.
    for code in [41, 42, 10] {
        server.world().refusal = Some(code);
        let error = refused(PASSWORD).await;
        assert!(error.contains("your password itself"), "{code}: {error}");
    }
    server.world().seen.clear();
    server.world().version = "1.12.0".into();
    assert!(refused(PASSWORD).await.contains("too old"));
    // Nothing of the sign-in was sent to one that is.
    assert!(
        server
            .take("ping")
            .iter()
            .all(|seen| seen.get("t").is_none())
    );
}

#[tokio::test]
async fn the_address_is_looked_at_before_anything_is_sent() {
    let server = Server::start().await;
    let ours = ours();
    // With no scheme, https is tried and http taken for this computer.
    let bare = server.address.trim_start_matches("http://");
    ours.sign_in(credentials(&format!("{bare}/app/#/album"), PASSWORD))
        .await
        .expect("it signs in");
    assert_eq!(
        kept(&ours.secrets).await["address"],
        format!("{}/", server.address)
    );
    let pings = server.take("ping");
    assert_eq!(pings.len(), 2);
    for name in ["u", "t", "s"] {
        assert_eq!(pings[0].get(name), None, "the first names nobody");
    }

    for address in [
        "ftp://music.example",
        "",
        "https://robin:hunter2@127.0.0.1",
        &format!("{}/nowhere", server.address),
    ] {
        let error = ours.sign_in(credentials(address, PASSWORD)).await;
        assert!(!error.expect_err("refused").to_string().contains("hunter2"));
    }
}

/// A server that sends everyone on to `to`, and notes what it was asked.
async fn one_that_redirects(to: String) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let target = target_of(&mut stream).await.ok().flatten();
            noted.lock().expect("held by no panic").extend(target);
            let reply = format!(
                "HTTP/1.1 307 Moved\r\nLocation: {to}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    (address, asked)
}

#[tokio::test]
async fn no_sign_in_goes_where_a_server_points() {
    let server = Server::start().await;
    // Under another host's name, with https and without, and on another
    // port of the same one.
    let elsewhere = server.address.replace("127.0.0.1", "localhost");
    let port = server.address.rsplit(':').next().expect("a port");
    let ours = ours();
    for (to, named) in [
        (elsewhere.clone(), "another host, localhost."),
        (
            elsewhere.replace("http:", "https:"),
            "another host, localhost.",
        ),
        (server.address.clone(), &format!("port {port} of the same")),
    ] {
        let (address, asked) = one_that_redirects(format!("{to}/rest/ping.view?key=1")).await;
        let error = ours.sign_in(credentials(&address, PASSWORD)).await;
        let error = error.expect_err("refused").to_string();
        assert!(error.contains(named), "{error}");
        assert!(!error.contains("ping") && !error.contains("key"), "{error}");
        assert!(server.world().seen.is_empty());
        assert!(
            asked
                .lock()
                .expect("no panic")
                .iter()
                .all(|t| !t.contains("&t="))
        );
    }

    // To another path of the same host it is followed first, with
    // nothing of the sign-in, and signed in to there.
    let old = format!("{}/old", server.address);
    ours.sign_in(credentials(&old, PASSWORD))
        .await
        .expect("it signs in");
    let found = kept(&ours.secrets).await["address"].clone();
    assert_eq!(found, json!(format!("{}/", server.address)));
    let (address, _) = one_that_redirects(format!("{}/rest/ping.view", server.address)).await;

    // A server that starts to redirect later is not followed at all.
    let mut text = kept(&ours.secrets).await;
    text["address"] = json!(address);
    let secrets = Arc::new(MemorySecrets::new());
    let text = text.to_string();
    secrets.save(PROVIDER_ID, &text).await.expect("it saves");
    server.world().seen.clear();
    let next = SubsonicProvider::new(secrets, None).expect("a provider");
    let error = next.home().await.expect_err("it has moved").to_string();
    assert!(error.contains("has moved"), "{error}");
    assert!(server.world().seen.is_empty());
}

#[tokio::test]
async fn a_server_that_is_away_is_a_network_problem_and_not_a_sign_out() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    // Nothing listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", gone.local_addr().expect("an address"));
    drop(gone);
    let mut text = kept(&ours.secrets).await;
    text["address"] = json!(address);
    let text = text.to_string();
    ours.secrets.save(PROVIDER_ID, &text).await.expect("saved");

    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    let error = next.home().await.expect_err("nothing there");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    assert!(!format!("{error} {error:?}").contains("127.0.0.1"));
}

#[tokio::test]
async fn a_changed_password_is_an_expired_sign_in() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().password = "another".into();
    // The refusal comes with HTTP's status for a success.
    let error = ours.library(LibrarySection::Albums).await;
    assert!(matches!(error, Err(ProviderError::AuthExpired)));
    assert_eq!(ours.auth_state().await, AuthState::Expired);
    assert!(matches!(ours.home().await, Err(ProviderError::AuthExpired)));

    // So it is found to be on the next start.
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    assert_eq!(next.auth_state().await, AuthState::Expired);
    next.sign_in(credentials(&server.address, "another"))
        .await
        .expect("it signs in again");
    next.home().await.expect("it works again");
}

/// Changes the password and signs in with the new one while the answer to
/// a request to `endpoint` is held back.
async fn sign_in_meanwhile<T>(
    server: &Server,
    provider: &SubsonicProvider,
    password: &str,
    endpoint: &str,
    asking: impl Future<Output = T>,
) -> T {
    let held = server.hold(endpoint);
    let meanwhile = async {
        held.asked.notified().await;
        server.world().password = password.into();
        let account = provider.sign_in(credentials(&server.address, password));
        account.await.expect("it signs in again");
        held.answer.notify_one();
    };
    tokio::join!(asking, meanwhile).0
}

#[tokio::test]
async fn a_late_refusal_says_nothing_about_a_newer_sign_in() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let asking = ours.library(LibrarySection::Playlists);
    let error = sign_in_meanwhile(&server, &ours, "another", "getPlaylists", asking)
        .await
        .expect_err("refused");
    // Not that the sign-in has run out: that would be taken to be about
    // the one there is now.
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    assert!(error.to_string().contains("Subsonic server"), "{error}");
    assert!(matches!(ours.auth_state().await, AuthState::SignedIn(_)));
    ours.home().await.expect("it is signed in");

    // Nor when the user has signed out meanwhile.
    let held = server.hold("getPlaylists");
    let leaving = async {
        held.asked.notified().await;
        server.world().password = "a third".into();
        ours.sign_out().await.expect("it signs out");
        held.answer.notify_one();
    };
    let (answer, ()) = tokio::join!(ours.library(LibrarySection::Playlists), leaving);
    let error = answer.expect_err("refused");
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    assert_eq!(ours.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn two_requests_refused_at_once_both_find_the_sign_in_run_out() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().password = "another".into();
    let held = server.hold("getPlaylists");
    let other = async {
        held.asked.notified().await;
        let error = ours.library(LibrarySection::Playlists).await;
        held.answer.notify_one();
        error
    };
    let (late, first) = tokio::join!(ours.library(LibrarySection::Playlists), other);
    assert!(matches!(first, Err(ProviderError::AuthExpired)));
    assert!(matches!(late, Err(ProviderError::AuthExpired)));
}

#[tokio::test]
async fn a_kept_sign_in_checked_late_gives_way_to_a_newer_one() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    let asking = next.auth_state();
    let state = sign_in_meanwhile(&server, &next, "another", api::PING, asking).await;
    assert!(matches!(state, AuthState::SignedIn(_)), "{state:?}");
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    next.home().await.expect("it is signed in");

    // Signed out meanwhile, it does not answer with who was there.
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    let held = server.hold(api::PING);
    let leaving = async {
        held.asked.notified().await;
        next.sign_out().await.expect("it signs out");
        held.answer.notify_one();
    };
    let (state, ()) = tokio::join!(next.auth_state(), leaving);
    assert_eq!(state, AuthState::SignedOut);
}

#[tokio::test]
async fn searches() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let found = ours.search(&SearchQuery::new(" tide ")).await.expect("ok");
    let titles: Vec<&str> = found.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Songs", "Albums"]);
    let track = found.tracks().next().expect("a track");
    assert_eq!(track.title, "Tide Table 2");
    assert_eq!(track.artist_line(), "The Paper Boats");
    assert_eq!(track.duration, Some(Duration::from_secs(180)));

    server.world().seen.clear();
    let only = SearchQuery {
        text: "MIXED".into(),
        filter: Some(SearchFilter::Playlists),
    };
    let found = ours.search(&only).await.expect("it searches");
    assert_eq!((found.shelves.len(), found.shelves[0].items.len()), (1, 1));
    // Nothing else was asked for.
    assert_eq!(server.world().seen.len(), 1);

    let nothing = ours.search(&SearchQuery::new("  ")).await;
    assert_eq!(nothing.expect("an answer"), SearchResults::default());
}

#[tokio::test]
async fn opens_an_album_an_artist_and_a_playlist() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;

    let (album, tracks) = ours.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!((album.title.as_str(), album.year), ("Low Tide", Some(2019)));
    assert_eq!(tracks.len(), 3);

    let (artist, page) = ours.artist(&id(ARTIST)).await.expect("it opens");
    assert_eq!(artist.name, "The Paper Boats");
    let titles: Vec<&str> = page.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Songs", "Albums"]);
    // A server that knows no top songs still has the artist.
    server.world().lacks.insert("getTopSongs".into());
    let (_, page) = ours.artist(&id(ARTIST)).await.expect("it opens");
    assert_eq!(page.shelves[0].title, "Albums");

    let (theirs, _) = ours.playlist(&id(THEIRS)).await.expect("it opens");
    assert_eq!(
        (theirs.editable, theirs.owner),
        (false, Some("wren".into()))
    );
    let (mine, tracks) = ours.playlist(&id(MIXED)).await.expect("it opens");
    assert!(mine.editable);
    // The film on it is not music.
    assert_eq!(tracks.len(), 3);

    for error in [
        ours.album(&id(ARTIST)).await.err(),
        ours.album(&id("../ping")).await.err(),
        ours.track(&id("so-99")).await.map(|_| unreachable!()).err(),
        ours.playlist(&id("a\nb"))
            .await
            .map(|_| unreachable!())
            .err(),
    ] {
        assert!(matches!(error, Some(ProviderError::NotFound(_))));
    }
}

#[tokio::test]
async fn a_long_library_is_read_in_parts_and_not_without_end() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    // Without covers, which are not what this is about.
    let plain = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    for (section, endpoint, offset) in [
        (LibrarySection::Tracks, "search3", "songOffset"),
        (LibrarySection::Albums, "getAlbumList2", "offset"),
    ] {
        server.world().songs = 1_100;
        server.world().seen.clear();
        assert_eq!(plain.library(section).await.expect("opens").len(), 1_100);
        let starts: Vec<usize> = server
            .take(endpoint)
            .iter()
            .map(|seen| seen.number(offset))
            .collect();
        assert_eq!(starts, [0, 500, 1_000]);

        server.world().songs = 5_000;
        let items = plain.library(section).await.expect("opens");
        assert_eq!(items.len(), MOST_OF_LIBRARY);
        assert_eq!(server.take(endpoint).len(), MOST_OF_LIBRARY / PAGE);
    }
}

#[tokio::test]
async fn a_like_is_a_star_and_a_dislike_takes_it_back() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let kelp: TrackId = id(KELP);
    let now = async || ours.track(&kelp).await.expect("a track").like;
    for status in [LikeStatus::Disliked, LikeStatus::Indifferent] {
        ours.rate(&kelp, LikeStatus::Liked).await.expect("ok");
        assert_eq!(now().await, LikeStatus::Liked);
        let liked = ours.library(LibrarySection::Liked).await.expect("ok");
        // The starred album is not a song.
        assert_eq!(liked.len(), 1);
        ours.rate(&kelp, status).await.expect("ok");
        assert_eq!(now().await, LikeStatus::Indifferent);
    }
}

#[tokio::test]
async fn edits_a_playlist() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let mixed: PlaylistId = id(MIXED);
    let songs = || server.world().playlists[MIXED].songs.clone();

    // It is on there twice, and goes from both places and no other.
    ours.playlist_remove(&mixed, &[id(KELP)])
        .await
        .expect("it is removed");
    assert_eq!(songs(), ["film", "so-2"]);

    // More than fit in one address go in several, both ways.
    server.world().songs = 250;
    server.world().seen.clear();
    let many: Vec<TrackId> = (1..=250).map(|n| id(&format!("so-{n}"))).collect();
    ours.playlist_add(&mixed, &many).await.expect("added");
    assert_eq!(
        (songs().len(), server.take("updatePlaylist").len()),
        (252, 3)
    );
    ours.playlist_remove(&mixed, &many).await.expect("removed");
    assert_eq!(songs(), ["film"]);

    ours.playlist_edit(&mixed, Some(" Renamed "), Some(" Words "))
        .await
        .expect("edited");
    {
        let world = server.world();
        let list = &world.playlists[MIXED];
        assert_eq!((&*list.name, &*list.comment), ("Renamed", "Words"));
    }

    // Someone else's.
    for result in [
        ours.playlist_add(&id(THEIRS), &[id(KELP)]).await,
        ours.playlist_remove(&id(THEIRS), &[id(KELP)]).await,
        ours.playlist_edit(&id(THEIRS), Some("Mine"), None).await,
        ours.playlist_delete(&id(THEIRS)).await,
    ] {
        let error = result.expect_err("not theirs to change").to_string();
        assert!(error.contains("does not let this account"), "{error}");
    }
}

#[tokio::test]
async fn a_playlist_on_an_ampache_stays_what_it_was_but_for_the_change() {
    let server = Server::start().await;
    server.world().ampache = true;
    let first = signed_in(&server).await;
    let mixed: PlaylistId = id(MIXED);
    let now = || {
        let world = server.world();
        let list = &world.playlists[MIXED];
        (list.songs.join(" "), list.public)
    };
    // A run that has asked the server nothing yet does not know what it is.
    let ours = SubsonicProvider::new(first.secrets.clone(), None).expect("a provider");
    ours.playlist_add(&mixed, &[id("so-3")]).await.expect("ok");
    assert_eq!(now(), ("so-1 film so-2 so-1 so-3".into(), true));
    // The first place is one of those that go.
    ours.playlist_remove(&mixed, &[id(KELP)]).await.expect("ok");
    assert_eq!(now(), ("film so-2 so-3".into(), true));
    ours.playlist_edit(&mixed, Some("Renamed"), None)
        .await
        .expect("edited");
    assert_eq!(now(), ("film so-2 so-3".into(), true));
    // One that is private is not made anything else.
    server.world().playlists.get_mut(MIXED).expect("it").public = false;
    ours.playlist_add(&mixed, &[id(KELP)]).await.expect("ok");
    assert_eq!(now(), ("film so-2 so-3 so-1".into(), false));

    let (mine, _) = ours.playlist(&mixed).await.expect("it opens");
    let (theirs, _) = ours.playlist(&id(THEIRS)).await.expect("it opens");
    assert_eq!((mine.editable, theirs.editable), (true, false));

    for (privacy, public) in [
        (PlaylistPrivacy::Private, false),
        (PlaylistPrivacy::Public, true),
    ] {
        let new = NewPlaylist {
            title: "New".into(),
            description: "Words".into(),
            privacy,
            tracks: vec![id(KELP)],
        };
        let made = ours.playlist_create(&new).await.expect("made");
        assert_eq!(server.world().playlists[made.id.raw()].public, public);
    }
}

#[tokio::test]
async fn nothing_is_removed_from_a_playlist_the_server_lists_in_part() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    // The stand-in leaves out what it does not have, and counts it.
    let songs = vec!["so-99".to_owned(), "so-2".into(), KELP.into()];
    let list = |world: &mut World| {
        world
            .playlists
            .get_mut(MIXED)
            .map(|l| l.songs = songs.clone())
    };
    list(&mut server.world()).expect("the list");
    ours.playlist_remove(&id(MIXED), &[id(KELP)])
        .await
        .expect_err("it could be the wrong one");
    assert_eq!(server.world().playlists[MIXED].songs, songs);
}

#[tokio::test]
async fn makes_a_playlist_with_all_that_belongs_to_it() {
    let server = Server::start().await;
    server.world().songs = 250;
    let ours = signed_in(&server).await;
    for (privacy, public) in [
        (PlaylistPrivacy::Private, false),
        (PlaylistPrivacy::Unlisted, false),
        (PlaylistPrivacy::Public, true),
    ] {
        let new = NewPlaylist {
            title: " New ".into(),
            description: "Words".into(),
            privacy,
            tracks: (1..=250).map(|n| id(&format!("so-{n}"))).collect(),
        };
        let made = ours.playlist_create(&new).await.expect("made");
        assert_eq!((&*made.title, made.track_count), ("New", Some(250)));
        let world = server.world();
        let list = &world.playlists[made.id.raw()];
        assert_eq!((list.songs.len(), list.public), (250, public));
        assert_eq!(list.comment, "Words");
        assert_eq!(list.songs[249], "so-250");
    }
}

#[tokio::test]
async fn covers_are_files_of_the_providers_own() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().seen.clear();
    let (album, tracks) = ours.album(&id(ALBUM)).await.expect("it opens");
    let asked = server.take("getCoverArt");
    // One for the album and all of its songs.
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("id"), Some("cover-1"));

    let address = &album.artwork.best_for(96).expect("a cover").url;
    let file = Url::parse(address).expect("an address").to_file_path();
    let file = file.expect("of a file");
    assert_eq!(std::fs::read(&file).expect("it is there"), PICTURE);
    assert!(file.starts_with(ours.scratch.path().join("subsonic/covers")));
    let name = file.file_name().and_then(|name| name.to_str());
    assert!(!name.expect("a name").contains("cover-1"));
    assert!(tracks.iter().all(|track| track.artwork == album.artwork));

    // It is not asked for again, in this run or the next.
    let next = SubsonicProvider::new(
        ours.secrets.clone(),
        Some(ours.scratch.path().join("subsonic")),
    )
    .expect("a provider");
    for provider in [&ours.provider, &next] {
        let (again, _) = provider.album(&id(ALBUM)).await.expect("it opens");
        assert_eq!(again.artwork, album.artwork);
    }
    assert!(server.take("getCoverArt").is_empty());

    // Unless the folder was emptied meanwhile.
    std::fs::remove_file(&file).expect("it was there");
    ours.album(&id(ALBUM)).await.expect("it opens");
    assert!(file.exists());
}

#[tokio::test]
async fn a_page_opens_without_the_covers_it_cannot_have() {
    let server = Server::start().await;
    // With nowhere to keep them nothing asks for any.
    let ours = signed_in(&server).await;
    let plain = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    server.world().seen.clear();
    let (album, _) = plain.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!(album.artwork, Default::default());
    assert!(server.take("getCoverArt").is_empty());

    // A server that has had enough is let be, and asked the next time.
    server.world().cover_status = 429;
    let (album, _) = ours.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!(album.artwork, Default::default());
    server.world().cover_status = 200;
    let (album, _) = ours.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!(album.artwork.0.len(), 1);
}

#[tokio::test]
async fn a_cover_that_went_wrong_is_asked_for_again_after_a_while() {
    let page = b"<!DOCTYPE html><title>One moment</title>".as_slice();
    for (status, error, cover, comes_back) in [
        (500, None, PICTURE, true),
        (403, None, PICTURE, true),
        // Something went wrong, and the server does not say what.
        (200, Some(0), PICTURE, true),
        // Whatever stands before the server answers in its place.
        (200, None, page, true),
        (404, None, PICTURE, false),
        (410, None, PICTURE, false),
        (200, Some(70), PICTURE, false),
        // Any other refusal that has a number of its own.
        (200, Some(10), PICTURE, false),
    ] {
        let server = Server::start().await;
        let ours = signed_in(&server).await;
        let shows = async || {
            let (album, _) = ours.album(&id(ALBUM)).await.expect("it opens");
            album.artwork != Default::default()
        };
        server.world().cover_status = status;
        server.world().cover_error = error;
        server.world().cover = cover;
        assert!(!shows().await);
        server.world().cover_status = 200;
        server.world().cover_error = None;
        server.world().cover = PICTURE;
        server.world().seen.clear();
        assert!(!shows().await, "{status} {error:?}");
        assert!(server.take("getCoverArt").is_empty(), "{status} {error:?}");

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(10 * 60)).await;
        tokio::time::resume();
        assert_eq!(shows().await, comes_back, "{status} {error:?}");
    }
}

#[tokio::test]
async fn a_page_does_not_wait_for_covers_without_end() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().songs = 10;
    server.world().cover_status = 0;
    server.world().seen.clear();
    let begun = std::time::Instant::now();
    let home = ours.home().await.expect("it opens");
    assert_eq!(home.shelves[0].items.len(), 10);
    assert!(begun.elapsed() < Duration::from_secs(10));
    // Nor is a server asked for more than a few at once: four, and four
    // more when those were given up on.
    assert_eq!(server.take("getCoverArt").len(), 8);
}

#[tokio::test]
async fn covers_that_never_come_do_not_keep_the_others_away() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().songs = 10;
    server.world().stuck = (1..=4).map(|number| format!("cover-{number}")).collect();
    let shown = async || {
        let albums = ours.library(LibrarySection::Albums).await;
        let albums = albums.expect("it opens");
        let covers = albums.iter().filter(|item| match item {
            Item::Album(album) => !album.artwork.0.is_empty(),
            _ => panic!("an album"),
        });
        covers.count()
    };
    shown().await;
    // They are let be, and the page does not wait for them again.
    let begun = std::time::Instant::now();
    assert_eq!(shown().await, 6);
    assert!(begun.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn plays_the_file_itself_unless_little_is_wanted() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    for quality in [AudioQuality::Normal, AudioQuality::High] {
        let file = stream(&ours, quality).await;
        assert!(
            file.url
                .starts_with(&format!("{}/rest/stream.view?id={KELP}&", server.address))
        );
        assert!(file.url.contains("format=raw") && !file.url.contains("maxBitRate"));
        assert_eq!(file.codec.as_deref(), Some("flac"));
        assert_eq!(file.bitrate_kbps, Some(900));
        assert_eq!(file.duration, Some(Duration::from_secs(180)));
    }
    let small = stream(&ours, AudioQuality::Low).await;
    assert!(small.url.contains("maxBitRate=128") && !small.url.contains("format=raw"));
    // No header says that this one needs care, and the server is on this
    // computer, which no proxy is asked for.
    assert!(small.headers.is_empty() && small.needs_care());
    assert_eq!(small.own_server, Some(OwnServer { direct: true }));
    assert_eq!((small.codec, small.bitrate_kbps), (None, Some(128)));

    let film = ours.playback(&id("film"), &ResolveOptions::default()).await;
    assert!(matches!(film, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn a_play_is_counted_and_home_follows() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let titles = async || {
        let home = ours.home().await.expect("it opens");
        let titles = home.shelves.into_iter().map(|shelf| shelf.title);
        titles.collect::<Vec<_>>().join(", ")
    };
    assert_eq!(titles().await, "Recently added, From your albums");
    ours.report_played(&id(KELP)).await.expect("taken");
    assert_eq!(server.world().played, [KELP]);
    assert_eq!(
        titles().await,
        "Recently added, Recently played, Played most, From your albums"
    );
}

#[tokio::test]
async fn a_play_is_counted_by_a_server_that_does_not_say_so() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().says_nothing = true;
    ours.report_played(&id(KELP)).await.expect("taken");
    assert_eq!(server.world().played, [KELP]);
    // One that is refused, or an endpoint that is not there, still fails.
    server.world().lacks.insert("scrobble".into());
    ours.report_played(&id(KELP)).await.expect_err("not there");
}

#[tokio::test]
async fn lyrics_with_and_without_the_additions() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let lyrics = async |provider: &SubsonicProvider, song: &str| {
        let lyrics = provider.lyrics(&id(song)).await.expect("an answer");
        lyrics.map(|lyrics| lyrics.body)
    };
    let Some(LyricsBody::Synced(lines)) = lyrics(&ours, KELP).await else {
        panic!("the lyrics are timed");
    };
    assert_eq!(lines[1].start, Duration::from_millis(2500));
    assert_eq!(lyrics(&ours, "so-2").await, None);
    // What the server can do is asked once.
    assert_eq!(server.take("getOpenSubsonicExtensions").len(), 1);

    server.world().open = false;
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    let plain = LyricsBody::Plain("A made-up line".into());
    assert_eq!(lyrics(&next, KELP).await, Some(plain));
    // The answer was for another song.
    assert_eq!(lyrics(&next, "so-2").await, None);
    server.world().lacks.insert("getLyrics".into());
    assert_eq!(lyrics(&next, KELP).await, None);
}

#[tokio::test]
async fn radio_goes_by_the_song_then_the_artist_then_not_at_all() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    for missing in ["", "getSimilarSongs"] {
        server.world().lacks.insert(missing.into());
        let radio = ours.radio(&id(KELP)).await.expect("an answer");
        let ids: Vec<&str> = radio.iter().map(|track| track.id.raw()).collect();
        assert_eq!(ids, ["so-2", "so-3"], "without {missing:?}");
    }
    server.world().lacks.insert("getSimilarSongs2".into());
    assert!(ours.radio(&id(KELP)).await.expect("an answer").is_empty());
}

/// Where a test's song goes.
fn target(folder: &Path) -> SaveTarget {
    SaveTarget::new(folder, "s1").expect("a target")
}

/// The names of what is in a folder.
fn within(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("a folder")
        .map(|entry| entry.expect("an entry").file_name())
        .map(|name| name.into_string().expect("a plain name"))
        .collect();
    names.sort();
    names
}

/// Saves a song into an empty folder that has to be empty again after.
async fn cannot_save(provider: &SubsonicProvider) -> ProviderError {
    let folder = Scratch::new();
    let track = plain_track(KELP);
    let saved = provider
        .save(&track, &target(folder.path()), &ResolveOptions::default())
        .await;
    assert!(within(folder.path()).is_empty(), "something was left");
    saved.expect_err("it cannot be saved")
}

/// A track with nothing to it but its id.
fn plain_track(raw: &str) -> Track {
    Track {
        id: id(raw),
        title: "Kelp Garden".into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        artwork: Artwork::default(),
        explicit: false,
        like: LikeStatus::Indifferent,
    }
}

/// Saves a song from a stand-in and asks for its audio, by an address that
/// is close by only for the choice of the proxy: this computer's own
/// number, written as an IPv6 one. For the test that has a proxy set.
pub(crate) async fn saves_from_where_only_the_wider_rule_reaches() {
    let server = Server::start().await;
    let address = server.address.replace("127.0.0.1", "[::ffff:7f00:1]");
    let ours = ours();
    ours.sign_in(credentials(&address, PASSWORD))
        .await
        .expect("it signs in");
    let folder = Scratch::new();
    let saved = ours
        .save(
            &plain_track(KELP),
            &target(folder.path()),
            &ResolveOptions::default(),
        )
        .await
        .expect("it is saved");
    assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
    let stream = stream(&ours, AudioQuality::Normal).await;
    assert!(stream.url.starts_with(&address), "it is there by that name");
    assert_eq!(stream.own_server, Some(OwnServer { direct: true }));
}

#[tokio::test]
async fn saves_the_file_the_server_has_with_its_cover() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let folder = Scratch::new();
    let target = target(folder.path());
    // What a run that was cut short left there is in nobody's way.
    std::fs::create_dir(target.scratch()).expect("a folder");
    std::fs::write(target.scratch().join("audio"), b"old").expect("a file");
    server.world().seen.clear();
    // The quality makes no difference: it is a copy to keep.
    let options = ResolveOptions {
        quality: AudioQuality::Low,
        ..ResolveOptions::default()
    };
    for _ in 0..2 {
        let saved = ours
            .save(&plain_track(KELP), &target, &options)
            .await
            .expect("it is saved");
        assert_eq!(saved.audio, folder.path().join("s1.flac"));
        assert_eq!(saved.note, None);
        assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
        let cover = saved.cover.expect("a cover");
        assert_eq!(cover, folder.path().join("s1.cover.jpg"));
        assert_eq!(std::fs::read(&cover).expect("it is there"), PICTURE);
        assert_eq!(within(folder.path()), ["s1.cover.jpg", "s1.flac"]);
    }
    let seen = std::mem::take(&mut server.world().seen);
    let asked: Vec<&str> = seen.iter().map(|seen| seen.endpoint.as_str()).collect();
    // The second time the cover is at hand.
    assert_eq!(
        asked,
        ["getSong", "download", "getCoverArt", "getSong", "download"]
    );
    assert_eq!(
        (seen[1].get("id"), seen[1].get("format")),
        (Some(KELP), Some("raw"))
    );

    // A film is not a song, whatever its id is put into.
    let film = ours.save(&plain_track("film"), &target, &options).await;
    assert!(matches!(film, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn a_song_the_server_converted_is_saved_as_what_it_is_and_the_user_told() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let sound = b"ID3\x04 made-up sound";
    server.world().sends = Raw::new(200, "audio/mpeg", sound.len(), sound);
    let folder = Scratch::new();
    let saved = ours
        .save(
            &plain_track(KELP),
            &target(folder.path()),
            &ResolveOptions::default(),
        )
        .await
        .expect("it is saved");
    assert_eq!(saved.audio, folder.path().join("s1.mp3"));
    assert!(saved.note.is_some_and(|note| note.contains("converted")));
}

#[tokio::test]
async fn a_song_is_saved_without_the_cover_it_cannot_have() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    // With nowhere to keep covers there are none.
    let plain = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    server.world().cover_status = 429;
    for provider in [&ours.provider, &plain] {
        let folder = Scratch::new();
        let saved = provider
            .save(
                &plain_track(KELP),
                &target(folder.path()),
                &ResolveOptions::default(),
            )
            .await
            .expect("it is saved");
        assert_eq!(saved.cover, None);
        assert_eq!(within(folder.path()), ["s1.flac"]);
    }
}

#[tokio::test]
async fn a_song_that_does_not_come_whole_leaves_nothing() {
    let server = Server::start().await;
    let mut ours = signed_in(&server).await;
    ours.provider.limits.stall = Duration::from_millis(300);

    // One that stops half way, and one that never begins.
    for sends in [
        Raw::that_hangs(),
        Raw {
            head: String::new(),
            body: Vec::new(),
            hangs: true,
        },
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours).await;
        assert!(error.to_string().contains("stopped sending"), "{error}");
        assert!(error.is_transient());
    }

    // One that breaks off before the length it gave.
    let song = song();
    server.world().sends = Raw::new(200, "audio/flac", song.len(), &song[..400_000]);
    let error = cannot_save(&ours).await;
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");

    // And one with nothing in it.
    server.world().sends = Raw::new(200, "audio/flac", 0, b"");
    let error = cannot_save(&ours).await;
    assert!(error.to_string().contains("empty"), "{error}");
}

#[tokio::test]
async fn a_server_that_sends_too_much_does_not_fill_the_disk() {
    let server = Server::start().await;
    let mut ours = signed_in(&server).await;
    ours.provider.limits.most = 300_000;
    let song = song();
    // One that says how much is coming, and one that does not and would
    // never be done.
    for sends in [
        Raw::song(),
        Raw {
            head: "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\n".into(),
            body: song.clone(),
            hangs: true,
        },
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours).await;
        assert!(error.to_string().contains("too large"), "{error}");
    }
    // As much as is allowed is not too much.
    ours.provider.limits.most = song.len() as u64;
    server.world().sends = Raw::song();
    let folder = Scratch::new();
    let track = plain_track(KELP);
    ours.save(&track, &target(folder.path()), &ResolveOptions::default())
        .await
        .expect("it is saved");
}

#[tokio::test]
async fn a_save_that_is_dropped_leaves_nothing() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().sends = Raw::that_hangs();
    let folder = Scratch::new();
    let (track, target) = (plain_track(KELP), target(folder.path()));
    let options = ResolveOptions::default();
    let some_is_written = async {
        let part = target.scratch().join("audio");
        while !std::fs::metadata(&part).is_ok_and(|about| about.len() > 0) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        saved = ours.save(&track, &target, &options) => panic!("it ended: {saved:?}"),
        () = some_is_written => {}
    }
    assert!(within(folder.path()).is_empty());
}

/// The API's own refusal, which comes as a success.
fn refusal(code: u64, words: &str) -> Raw {
    let inside = json!({ "status": "failed", "version": "1.16.1",
        "error": { "code": code, "message": words } });
    let whole = json!({ "subsonic-response": inside }).to_string();
    Raw::new(200, "application/json", whole.len(), whole.as_bytes())
}

#[tokio::test]
async fn what_is_not_the_song_is_not_saved_as_one() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let long = [&b"{"[..], &[b' '; 200_000]].concat();
    for (kind, body) in [
        ("text/html", &b"<html>Welcome</html>"[..]),
        // A page under a song's name, and an answer that is none.
        ("audio/flac", b"\r\n<!DOCTYPE html>"),
        (
            "application/json",
            b"{\"subsonic-response\":{\"status\":\"ok\"}}",
        ),
        ("application/json", &long),
    ] {
        server.world().sends = Raw::new(200, kind, body.len(), body);
        let error = cannot_save(&ours).await.to_string();
        assert!(error.contains("other than the song"), "{kind}: {error}");
    }
    for (sends, words) in [
        (refusal(50, ""), "does not let this account"),
        (refusal(70, ""), "not found"),
        (refusal(0, ""), "could not do that"),
        (Raw::new(403, "text/html", 0, b""), "does not let"),
        (Raw::new(404, "text/plain", 0, b""), "does not have that"),
        (Raw::new(206, "audio/flac", 4, b"fLaC"), "206"),
        (Raw::new(503, "text/html", 0, b""), "not ready"),
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours).await.to_string();
        assert!(error.contains(words), "{words}: {error}");
    }
    assert!(matches!(ours.auth_state().await, AuthState::SignedIn(_)));
}

#[tokio::test]
async fn a_save_does_not_go_where_a_server_points() {
    let (server, elsewhere) = (Server::start().await, Server::start().await);
    let ours = signed_in(&server).await;
    let mut sends = Raw::new(302, "audio/flac", 0, b"");
    sends.head += &format!("Location: {}/rest/download.view\r\n", elsewhere.address);
    server.world().sends = sends;
    let error = cannot_save(&ours).await.to_string();
    assert!(error.contains("has moved"), "{error}");
    assert!(elsewhere.world().seen.is_empty());
}

#[tokio::test]
async fn only_who_is_signed_in_saves() {
    let server = Server::start().await;
    let error = cannot_save(&ours()).await;
    assert!(matches!(error, ProviderError::AuthRequired), "{error:?}");

    // Found out from the answer that comes in the song's place.
    let ours = signed_in(&server).await;
    server.world().sends = refusal(40, "");
    let error = cannot_save(&ours).await;
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(ours.auth_state().await, AuthState::Expired);
}

/// Somewhere for log lines to go.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("no panic").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nothing_shown_or_logged_holds_the_sign_in() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // For every thread, and so for every test running beside this one:
    // tracing settles per place in the code whether anyone listens, and a
    // listener for one thread alone can miss what another settled first.
    tracing::subscriber::set_global_default(subscriber).expect("the only one");

    let server = Server::start().await;
    let mut ours = ours();
    ours.provider.limits.stall = Duration::from_millis(300);
    let given = server.credentials();
    let mut shown = vec![format!("{given:?}")];
    shown.push(format!("{:?}", ours.sign_in(given).await));
    let pair = kept(&ours.secrets).await;
    let text = |name: &str| pair[name].as_str().expect("text").to_owned();
    let mut secrets = vec![text("salt"), text("token"), PASSWORD.to_owned()];

    let session = ours.session().await.expect("signed in");
    shown.push(format!(
        "{session:?} {:?} {:?}",
        ours.provider, ours.secrets
    ));
    // Covers and all: what is shown here is what the window, MPRIS and
    // the desktop get.
    shown.push(format!("{:?}", ours.search(&SearchQuery::new("e")).await));
    shown.push(format!("{:?}", ours.home().await));
    let (album, tracks) = ours.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!(album.artwork.0.len(), 1);
    shown.push(format!("{album:?} {tracks:?}"));

    let found = ours.playback(&id(KELP), &ResolveOptions::default()).await;
    shown.push(format!("{found:?}"));
    // The one place that has to have it, so this is not a test of nothing.
    let stream = stream(&ours, AudioQuality::Normal).await;
    assert!(stream.url.contains(&secrets[0]) && stream.url.contains(&secrets[1]));
    shown.push(format!("{stream:?}"));

    let folder = Scratch::new();
    let saved = ours
        .save(
            &plain_track(KELP),
            &target(folder.path()),
            &ResolveOptions::default(),
        )
        .await;
    assert!(saved.as_ref().is_ok_and(|saved| saved.cover.is_some()));
    shown.push(format!("{saved:?}"));

    let mut fail = |error: ProviderError| {
        let source = std::error::Error::source(&error).map(ToString::to_string);
        shown.push(format!("{error} {error:?} {source:?}"));
    };
    // A save that goes wrong, on a server that repeats what it was asked.
    let repeats = format!("{SERVERS_WORDS} {}", stream.url);
    let page = format!("<p>{repeats}</p>");
    let page = |status| Raw::new(status, "text/html", page.len(), page.as_bytes());
    let mut moved = page(302);
    moved.head += &format!("Location: {}\r\n", stream.url);
    for sends in [
        refusal(0, &repeats),
        refusal(50, &repeats),
        page(200),
        page(403),
        page(500),
        moved,
        Raw::new(200, "audio/flac", 1_000_000, b"fLaC"),
        Raw::that_hangs(),
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours).await;
        let words = format!("{error} {error:?}");
        for not_said in [SERVERS_WORDS, "127.0.0.1", "/rest/"] {
            assert!(!words.contains(not_said), "{not_said} is in: {words}");
        }
        fail(error);
    }
    // Refused by the server, which repeats the request in its words.
    fail(ours.album(&id("al-99")).await.expect_err("not there"));
    fail(
        ours.playlist_delete(&id(THEIRS))
            .await
            .expect_err("not allowed"),
    );
    server.world().lacks.insert("getStarred2".into());
    let starred = ours.library(LibrarySection::Liked).await;
    fail(starred.expect_err("no such thing"));
    server.world().password = "another".into();
    fail(cannot_save(&ours).await);
    fail(ours.home().await.expect_err("expired"));
    // Refused when the user has signed in afresh, twice over.
    let mut also_secret = async || {
        let pair = kept(&ours.secrets).await;
        for name in ["salt", "token"] {
            secrets.push(pair[name].as_str().expect("text").to_owned());
        }
    };
    let given = credentials(&server.address, "another");
    ours.sign_in(given).await.expect("it signs in again");
    also_secret().await;
    let asking = ours.library(LibrarySection::Playlists);
    let late = sign_in_meanwhile(&server, &ours, "sea glass", "getPlaylists", asking).await;
    also_secret().await;
    fail(late.expect_err("refused"));
    secrets.push("sea glass".into());
    // And by nobody being there.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let mut away = pair.clone();
    away["address"] = json!(format!("http://{}", gone.local_addr().expect("one")));
    drop(gone);
    let away = away.to_string();
    ours.secrets.save(PROVIDER_ID, &away).await.expect("saved");
    let next = SubsonicProvider::new(ours.secrets.clone(), None).expect("a provider");
    let _ = next.auth_state().await;
    fail(cannot_save(&next).await);
    fail(next.home().await.expect_err("nobody there"));

    let logged = String::from_utf8(log.0.lock().expect("no panic").clone()).expect("text");
    assert!(
        logged.contains("getAlbum"),
        "the endpoint is what is logged"
    );
    assert!(logged.contains("download"), "for a save as well");
    assert!(logged.contains("no longer used"), "and the late refusal");
    shown.push(logged);
    for text in &shown {
        for secret in &secrets {
            assert!(!text.contains(secret), "{secret} is in: {text}");
        }
    }
}

/// A keyring that is not there.
struct NoSecrets;

#[async_trait]
impl SecretStore for NoSecrets {
    fn place(&self) -> String {
        "nowhere".into()
    }

    async fn load(&self, _: &str) -> Result<Option<String>, SecretError> {
        Err(SecretError("there is no keyring".into()))
    }

    async fn save(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError("there is no keyring".into()))
    }

    async fn clear(&self, _: &str) -> Result<(), SecretError> {
        Err(SecretError("there is no keyring".into()))
    }
}

#[tokio::test]
async fn without_a_keyring_the_sign_in_lasts_until_the_program_ends() {
    let server = Server::start().await;
    let provider = SubsonicProvider::new(Arc::new(NoSecrets), None).expect("a provider");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider.home().await.expect("it opens");
    // It is signed out, and says that something may still be kept.
    provider.sign_out().await.expect_err("nothing was cleared");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
}
