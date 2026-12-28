// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for a Lyrion server.
//!
//! The stand-in does what Lyrion Music Server 9.1.1 was seen to do, its
//! odd sides above all: a question it cannot answer ends the connection,
//! the file of a song it does not have never comes and never fails, a
//! playlist given another's name puts an end to that other, and a part of
//! a longer file that is put on a playlist loses its title. The people
//! and the music are made up.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use azmusic_model::{Artwork, LyricsBody};
use azmusic_provider::testkit::{check_account, check_members_only};
use azmusic_provider::{AudioQuality, MemorySecrets, OwnServer, SecretError};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use super::*;

const PASSWORD: &str = "correct: horse é";
/// A song that is a part of a longer file, and one of an MP3 file.
const PART: u64 = 900;
const MP3_PART: u64 = 901;
/// A song a plugin has from another service.
const FOREIGN: &str = "service://track/7";
const MIXED: u64 = 71;
const THEIRS: u64 = 72;
/// Enough of a picture to be taken for one.
const PICTURE: &[u8] = b"\xff\xd8\xff\xe0 a made-up cover";
/// Something a server says that no error may repeat.
const SERVERS_WORDS: &str = "mind the gap";

/// A folder of a test's own, gone when the test is.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-lyrion-{}-{made}", std::process::id());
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
            ..Self::new(200, "audio/x-flac", song.len(), &song[..song.len() / 2])
        }
    }

    /// Nothing at all, and no end to it: what the server does for a song
    /// it does not have.
    fn that_never_begins() -> Self {
        Self {
            head: String::new(),
            body: Vec::new(),
            hangs: true,
        }
    }

    async fn send(&self, stream: &mut TcpStream) -> std::io::Result<()> {
        if !self.head.is_empty() {
            stream.write_all(self.head.as_bytes()).await?;
            stream.write_all(b"\r\n").await?;
            stream.write_all(&self.body).await?;
        }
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
#[derive(Debug, Clone, Default)]
struct Seen {
    /// Everything before the body, as it came.
    head: String,
    target: String,
    authorization: Option<String>,
    /// The command, for a question.
    command: Vec<String>,
}

impl Seen {
    /// What it is about: a command's first word, or `cover` or `download`.
    fn about(&self) -> &str {
        match self.command.first() {
            Some(first) => first,
            None if self.target.contains("/cover") => "cover",
            None => "download",
        }
    }

    /// What was given under a name.
    fn get(&self, name: &str) -> Option<&str> {
        self.command.iter().find_map(|word| {
            let (known, value) = word.split_once(':')?;
            (known == name).then_some(value)
        })
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.get(name).and_then(|text| text.parse().ok())
    }

    /// Where a part of a list begins and how long it is, the first two
    /// numbers after the command's name.
    fn part(&self) -> (usize, usize) {
        let mut numbers = self.command.iter().filter_map(|word| word.parse().ok());
        let from = numbers.next().expect("a part begins somewhere");
        (from, numbers.next().expect("a part has a length"))
    }
}

#[derive(Debug, Clone)]
struct List {
    name: String,
    /// The addresses of what is on it.
    songs: Vec<String>,
    /// Whether a plugin has it from another service.
    foreign: bool,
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
    /// The user name and password it asks for, if any.
    login: Option<(String, String)>,
    /// The commands it cannot do.
    lacks: BTreeSet<String>,
    /// How many songs, and albums, the library holds.
    songs: u64,
    /// The folder its music is in, which a song's address begins with.
    folder: String,
    /// The favourites: addresses, some more than once.
    favourites: Vec<String>,
    /// The ones in the folder among them.
    in_folder: Vec<String>,
    playlists: BTreeMap<u64, List>,
    made: u64,
    /// The songs whose title the server has lost.
    spoiled: BTreeSet<String>,
    /// Whether it has a folder for playlists.
    keeps_playlists: bool,
    /// The status its covers come with. Nothing for one that never comes.
    cover_status: u16,
    /// What comes for a song's file.
    sends: Raw,
    /// The command whose next request waits, and what it waits for.
    holds: Option<(String, Arc<Held>)>,
    seen: Vec<Seen>,
}

/// A stand-in server, which goes with the test's runtime.
struct Server {
    address: String,
    world: Arc<Mutex<World>>,
}

impl Server {
    /// One with a password.
    async fn start() -> Self {
        let server = Self::open().await;
        server.world().login = Some(("robin".into(), PASSWORD.into()));
        server
    }

    /// One that asks nobody who they are.
    async fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let url = |number: u64| format!("file:///music/{number}.flac");
        let world = Arc::new(Mutex::new(World {
            login: None,
            lacks: BTreeSet::new(),
            songs: 3,
            folder: "file:///music".into(),
            favourites: Vec::new(),
            in_folder: Vec::new(),
            playlists: BTreeMap::from([
                (
                    MIXED,
                    List {
                        name: "A mixed bag".into(),
                        songs: vec![url(1), FOREIGN.into(), url(2), url(1)],
                        foreign: false,
                    },
                ),
                (
                    THEIRS,
                    List {
                        name: "A stranger's list".into(),
                        songs: vec![url(1)],
                        foreign: true,
                    },
                ),
            ]),
            made: 100,
            spoiled: BTreeSet::new(),
            keeps_playlists: true,
            cover_status: 200,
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

    fn set_password(&self, password: &str) {
        self.world().login = Some(("robin".into(), password.into()));
    }

    /// Holds back the answer to the next request about something.
    fn hold(&self, about: &str) -> Arc<Held> {
        let held = Arc::new(Held::default());
        self.world().holds = Some((about.to_owned(), held.clone()));
        held
    }

    /// The requests about something since the last time any were taken.
    fn take(&self, about: &str) -> Vec<Seen> {
        std::mem::take(&mut self.world().seen)
            .into_iter()
            .filter(|seen| seen.about() == about)
            .collect()
    }

    fn list(&self, number: u64) -> Vec<String> {
        self.world().playlists[&number].songs.clone()
    }
}

fn credentials(address: &str, password: &str) -> Credentials {
    Credentials::Server {
        address: address.into(),
        username: " robin ".into(),
        password: password.into(),
    }
}

/// What goes in the header for a password.
fn basic(password: &str) -> String {
    let pair = format!("robin:{password}");
    format!("Basic {}", openssl::base64::encode_block(pair.as_bytes()))
}

/// Reads one request. `None` for what is not HTTP: someone is trying
/// https, which this server does not speak.
async fn read(stream: &mut TcpStream) -> std::io::Result<Option<Seen>> {
    let mut bytes = Vec::new();
    let end = loop {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        bytes.extend_from_slice(&chunk[..got]);
        if got == 0 || bytes[0] == 0x16 {
            return Ok(None);
        }
        if let Some(end) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let header = |name: &str| {
        head.lines().find_map(|line| {
            let (known, value) = line.split_once(": ")?;
            known.eq_ignore_ascii_case(name).then(|| value.to_owned())
        })
    };
    let length: usize = header("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    while bytes.len() < end + length {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        if got == 0 {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk[..got]);
    }
    let command = if length == 0 {
        Vec::new()
    } else {
        let body: Value = serde_json::from_slice(&bytes[end..]).expect("a question is JSON");
        assert_eq!(body["method"], "slim.request");
        assert_eq!(body["params"][0], "", "azmusic has no player");
        serde_json::from_value(body["params"][1].clone()).expect("words")
    };
    // The server takes such a request for one a web page made.
    assert!(header("referer").is_none() && header("origin").is_none());
    Ok(Some(Seen {
        target: head.split(' ').nth(1).expect("a target").to_owned(),
        authorization: header("authorization"),
        command,
        head,
    }))
}

async fn serve(mut stream: TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let Some(seen) = read(&mut stream).await? else {
        return Ok(());
    };
    let held = {
        let mut world = world.lock().expect("no test panicked holding it");
        world.seen.push(seen.clone());
        world.holds.take_if(|(about, _)| about == seen.about())
    };
    if let Some((_, held)) = held {
        held.asked.notify_one();
        held.answer.notified().await;
    }
    let raw = {
        let mut world = world.lock().expect("no test panicked holding it");
        world.answer(&seen)
    };
    match raw {
        Some(raw) => raw.send(&mut stream).await,
        // Something was wrong with what it was asked.
        None => stream.shutdown().await,
    }
}

impl World {
    fn answer(&mut self, seen: &Seen) -> Option<Raw> {
        // Where it was before it moved.
        if let Some(now) = seen.target.strip_prefix("/old/") {
            let mut raw = Raw::new(307, "text/plain", 0, b"");
            raw.head += &format!("Location: /{now}\r\n");
            return Some(raw);
        }
        if let Some((user, password)) = &self.login {
            let pair = format!("{user}:{password}");
            let wanted = format!("Basic {}", openssl::base64::encode_block(pair.as_bytes()));
            if seen.authorization.as_ref() != Some(&wanted) {
                // Some do repeat what they were asked.
                let page = format!("<HTML>{SERVERS_WORDS} {}</HTML>", seen.head);
                let mut raw = Raw::new(401, "text/html", page.len(), page.as_bytes());
                raw.head += "WWW-Authenticate: Basic realm=\"Lyrion Music Server\"\r\n";
                return Some(raw);
            }
        } else {
            assert_eq!(seen.authorization, None, "nobody asked for a password");
        }
        if seen.target.starts_with("/music/") {
            if seen.target.contains("/cover") {
                assert_eq!(seen.target, "/music/4b64740f/cover_400x400_o");
                return Some(match self.cover_status {
                    0 => Raw::that_never_begins(),
                    status => Raw::new(status, "image/jpeg", PICTURE.len(), PICTURE),
                });
            }
            return Some(self.sends.clone());
        }
        if seen.target != "/jsonrpc.js" {
            let page = b"<html>Nothing here</html>";
            return Some(Raw::new(404, "text/html", page.len(), page));
        }
        if self.lacks.contains(seen.about()) {
            return None;
        }
        let result = self.give(seen)?;
        let body = json!({ "id": 1, "method": "slim.request", "params": ["", seen.command],
            "result": result })
        .to_string();
        Some(Raw::new(
            200,
            "application/json",
            body.len(),
            body.as_bytes(),
        ))
    }

    fn url(&self, number: u64) -> String {
        match number {
            PART => format!("{}/whole.flac#0-4", self.folder),
            MP3_PART => format!("{}/both.mp3#0-4", self.folder),
            _ => format!("{}/{number}.flac", self.folder),
        }
    }

    fn all_songs(&self) -> Vec<Value> {
        (1..=self.songs)
            .chain([PART, MP3_PART].into_iter().filter(|_| self.songs < 10))
            .map(|number| self.song(number))
            .collect()
    }

    fn song(&self, number: u64) -> Value {
        let url = self.url(number);
        let title = match number {
            _ if self.spoiled.contains(&url) => "whole".to_owned(),
            1 => "Kelp Garden".to_owned(),
            PART => format!("Half {number}"),
            // Nothing says that a title is short, or one line.
            MP3_PART => format!("Half\n{number}{}", " on and on".repeat(100)),
            _ => format!("Tide Table {number}"),
        };
        json!({
            "id": number, "title": title, "url": url, "remote": "0",
            "artist": "The Paper Boats", "artist_ids": "5",
            "album": "Low Tide", "album_id": "3", "duration": 180.5, "coverid": "4b64740f",
            "type": if number == MP3_PART { "mp3" } else { "flc" }, "bitrate": "900kbps VBR",
        })
    }

    fn at(&self, url: &str) -> Option<Value> {
        self.all_songs().into_iter().find(|song| song["url"] == url)
    }

    fn album(number: u64) -> Value {
        json!({
            "id": number, "album": if number == 3 { "Low Tide" } else { "High Water" },
            "year": 2019, "artist": "The Paper Boats", "artist_id": 5,
            "artists": "The Paper Boats", "artist_ids": "5", "performance": "",
            "artwork_track_id": "4b64740f",
        })
    }

    /// One part of a list, under its name and with how many there are.
    fn part(seen: &Seen, name: &str, all: Vec<Value>) -> Value {
        let (from, most) = seen.part();
        assert!(most <= PAGE);
        let count = all.len();
        let some: Vec<Value> = all.into_iter().skip(from).take(most).collect();
        let mut result = json!({ "count": count });
        if !some.is_empty() {
            result[name] = json!(some);
        }
        result
    }

    fn list_with(&self, name: &str) -> Option<u64> {
        let mut lists = self.playlists.iter();
        lists
            .find(|(_, list)| list.name == name)
            .map(|(number, _)| *number)
    }

    fn give(&mut self, seen: &Seen) -> Option<Value> {
        let words: Vec<&str> = seen.command.iter().map(String::as_str).collect();
        let named = |item: &Value, name: &str| {
            let name = item[name].as_str().unwrap_or_default().to_lowercase();
            seen.get("search")
                .is_none_or(|text| name.contains(&text.to_lowercase()))
        };
        match words[..] {
            ["serverstatus", ..] => Some(
                serde_json::from_str(include_str!("fixtures/serverstatus.json"))
                    .expect("a recording is JSON"),
            ),
            ["titles", ..] => {
                assert!(!seen.get("search").unwrap_or_default().starts_with("sql="));
                assert!(
                    seen.get("tags").expect("fields").contains('l'),
                    "it has no list without the album"
                );
                let mut songs = self.all_songs();
                songs.retain(|song| {
                    named(song, "title")
                        && seen.number("track_id").is_none_or(|id| song["id"] == id)
                        && seen.number("album_id").is_none_or(|id| id == 3)
                        && seen.number("artist_id").is_none_or(|id| id == 5)
                });
                Some(Self::part(seen, "titles_loop", songs))
            }
            ["albums", ..] => {
                let mut albums: Vec<Value> = (3..3 + self.songs).map(Self::album).collect();
                albums.retain(|album| {
                    named(album, "album")
                        && seen.number("album_id").is_none_or(|id| album["id"] == id)
                        && seen.number("artist_id").is_none_or(|id| id == 5)
                });
                Some(Self::part(seen, "albums_loop", albums))
            }
            ["artists", ..] => {
                let mut artists = vec![json!({ "id": 5, "artist": "The Paper Boats" })];
                artists.retain(|artist| {
                    named(artist, "artist") && seen.number("artist_id").is_none_or(|id| id == 5)
                });
                Some(Self::part(seen, "artists_loop", artists))
            }
            ["songinfo", ..] => {
                let song = match (seen.get("url"), seen.number("track_id")) {
                    (Some(url), _) => self.at(url),
                    (_, Some(number)) => self.at(&self.url(number)),
                    _ => None,
                };
                let Some(mut song) = song else {
                    return Some(json!({}));
                };
                if seen.get("tags").expect("fields").contains('w') && song["id"] == 1 {
                    song["lyrics"] = json!("[00:01.00]A made-up line\n[00:02.50]And another");
                }
                let fields = song.as_object().expect("fields").clone();
                let fields: Vec<Value> = fields
                    .into_iter()
                    .map(|(name, value)| json!({ name: value }))
                    .collect();
                Some(json!({ "songinfo_loop": fields }))
            }
            ["favorites", "items", ..] => {
                let song = |url: &String| {
                    json!({ "id": "e8cb4c87.0", "name": "x", "type": "audio",
                        "url": url, "isaudio": 1, "hasitems": 0 })
                };
                let folder = json!({ "id": "e8cb4c87.1", "name": "Folder", "hasitems": 1 });
                let radio = json!({ "id": "e8cb4c87.2", "name": "Radio", "type": "audio",
                    "url": "http://radio.invalid/stream", "isaudio": 1, "hasitems": 0 });
                let rows: Vec<Value> = match seen.get("item_id") {
                    None => [folder, radio]
                        .into_iter()
                        .chain(self.favourites.iter().map(song))
                        .collect(),
                    Some("0") => self.in_folder.iter().map(song).collect(),
                    Some(other) => panic!("there is no folder {other}"),
                };
                Some(json!({ "count": rows.len(), "title": "Favorites", "loop_loop": rows }))
            }
            ["favorites", "exists", url] => {
                let all = || self.in_folder.iter().chain(&self.favourites);
                Some(json!({ "exists": u8::from(all().any(|one| one == url)) }))
            }
            ["favorites", "add", ..] => {
                assert!(seen.get("title").is_some());
                self.favourites.push(seen.get("url")?.to_owned());
                Some(json!({ "count": 1 }))
            }
            ["favorites", "delete", ..] => {
                // One at a time, the last there is.
                let url = seen.get("url")?;
                for songs in [&mut self.favourites, &mut self.in_folder] {
                    if let Some(place) = songs.iter().rposition(|one| one == url) {
                        songs.remove(place);
                        break;
                    }
                }
                Some(json!({}))
            }
            ["playlists", first, ..] if first.parse::<usize>().is_ok() => {
                let mut lists = Vec::new();
                for (number, list) in &self.playlists {
                    lists.push(json!({
                        "id": number, "playlist": list.name, "remote": u8::from(list.foreign),
                        "url": if list.foreign {
                            format!("service://playlist/{number}")
                        } else {
                            format!("file:///playlist/{number}.m3u")
                        },
                        "extid": null,
                    }));
                }
                Some(Self::part(seen, "playlists_loop", lists))
            }
            ["playlists", "tracks", ..] => {
                let list = self.playlists.get(&seen.number("playlist_id")?);
                let songs = list.map(|list| list.songs.clone()).unwrap_or_default();
                let songs = songs
                    .iter()
                    .map(|url| {
                        self.at(url).unwrap_or_else(|| {
                            json!({ "id": "-94132566072320", "title": "Elsewhere", "url": url,
                                "remote": 1 })
                        })
                    })
                    .collect();
                Some(Self::part(seen, "playlisttracks_loop", songs))
            }
            ["playlists", "new", ..] => {
                if !self.keeps_playlists {
                    return None;
                }
                // What cannot be in a file's name becomes a space.
                let name = seen.get("name")?.replace([':', '/'], " ");
                if let Some(number) = self.list_with(&name) {
                    return Some(json!({ "overwritten_playlist_id": number }));
                }
                self.made += 1;
                self.playlists.insert(
                    self.made,
                    List {
                        name,
                        songs: Vec::new(),
                        foreign: false,
                    },
                );
                Some(json!({ "playlist_id": self.made }))
            }
            ["playlists", "rename", ..] => {
                let number = seen.number("playlist_id")?;
                let name = seen.get("newname")?.to_owned();
                self.playlists.get(&number)?;
                let taken = self.list_with(&name);
                if seen.get("dry_run").is_none() {
                    if let Some(other) = taken.filter(|other| *other != number) {
                        self.playlists.remove(&other);
                    }
                    self.playlists.get_mut(&number)?.name = name;
                }
                Some(taken.map_or(
                    json!({}),
                    |other| json!({ "overwritten_playlist_id": other }),
                ))
            }
            ["playlists", "delete", ..] => {
                self.playlists.remove(&seen.number("playlist_id")?)?;
                Some(json!({}))
            }
            ["playlists", "edit", ..] => {
                let list = self.playlists.get_mut(&seen.number("playlist_id")?)?;
                if seen.get("cmd") == Some("delete") {
                    let place = usize::try_from(seen.number("index")?).ok()?;
                    if place < list.songs.len() {
                        list.songs.remove(place);
                    }
                    return Some(json!({}));
                }
                assert_eq!(seen.get("cmd"), Some("add"));
                assert_eq!(seen.get("title"), None, "it would rename the song");
                let url = seen.get("url")?.to_owned();
                if url.contains('#') {
                    self.spoiled.insert(url.clone());
                }
                if !list.songs.contains(&url) {
                    list.songs.push(url);
                }
                Some(json!({}))
            }
            _ => None,
        }
    }
}

/// A provider with a cache folder, which goes when the last is dropped.
struct Ours {
    provider: LyrionProvider,
    secrets: Arc<MemorySecrets>,
    scratch: Scratch,
}

impl std::ops::Deref for Ours {
    type Target = LyrionProvider;

    fn deref(&self) -> &LyrionProvider {
        &self.provider
    }
}

fn ours() -> Ours {
    let secrets = Arc::new(MemorySecrets::new());
    let scratch = Scratch::new();
    let provider = LyrionProvider::new(secrets.clone(), Some(scratch.path().join("lyrion")))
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
    server.world().seen.clear();
    ours
}

fn id<T: std::str::FromStr>(raw: impl std::fmt::Display) -> T
where
    T::Err: std::fmt::Debug,
{
    format!("lyrion:{raw}").parse().expect("an id")
}

/// The id of a song the stand-in has.
fn track_id(server: &Server, number: u64) -> TrackId {
    let song = server.world().song(number);
    let provider = ProviderId::new(PROVIDER_ID).expect("static id is valid");
    let reader = Reader {
        provider: &provider,
        pictures: Pictures::default(),
        favourites: HashSet::new(),
    };
    reader
        .track(&Row::new(Kind::Song, song))
        .expect("a track")
        .id
}

fn list_id(number: u64) -> PlaylistId {
    id(format!("p{number}"))
}

async fn kept(secrets: &MemorySecrets) -> Value {
    let text = secrets.load(PROVIDER_ID).await.expect("it loads");
    serde_json::from_str(&text.expect("something is kept")).expect("JSON")
}

async fn stream(provider: &LyrionProvider, track: &TrackId) -> StreamDescriptor {
    match provider.playback(track, &ResolveOptions::default()).await {
        Ok(Playback::Stream(stream)) => stream,
        other => panic!("expected a stream, got {other:?}"),
    }
}

/// The titles of what a page holds.
fn titles(items: &[Item]) -> Vec<&str> {
    items
        .iter()
        .map(|item| match item {
            Item::Track(track) => track.title.as_str(),
            Item::Album(album) => album.title.as_str(),
            Item::Artist(artist) => artist.name.as_str(),
            Item::Playlist(playlist) => playlist.title.as_str(),
            other => panic!("nothing here is {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn follows_the_rules_for_a_service_with_members_only() {
    for server in [Server::start().await, Server::open().await] {
        let (ours, kelp) = (ours(), track_id(&server, 1));
        check_members_only(&ours.provider, server.credentials(), &kelp).await;
        check_account(&ours.provider, server.credentials(), &kelp).await;
    }
}

/// Holds a real server to the same rules. It makes, changes and deletes a
/// playlist of its own, and takes the song it is given to and from the
/// favourites and the first playlist there is, so give it a server that
/// is there to be tried:
///
/// ```text
/// AZMUSIC_LYRION=127.0.0.1:9000 [AZMUSIC_LYRION_USER=… AZMUSIC_LYRION_PASSWORD=…] \
///     cargo test -p azmusic-provider-lyrion -- --ignored
/// ```
#[tokio::test]
#[ignore = "needs a real server"]
async fn a_real_server_follows_them_too() {
    let given = |name: &str| std::env::var(name).unwrap_or_default();
    let credentials = Credentials::Server {
        address: given("AZMUSIC_LYRION"),
        username: given("AZMUSIC_LYRION_USER"),
        password: given("AZMUSIC_LYRION_PASSWORD"),
    };
    let ours = ours();
    ours.sign_in(credentials.clone()).await.expect("signed in");
    let songs = ours.library(LibrarySection::Tracks).await.expect("songs");
    let session = ours.session().await.expect("signed in");
    let mut whole = None;
    for item in songs {
        let Item::Track(track) = item else { continue };
        let row = ours.song(&session, &track.id).await;
        if !row.expect("it is there").is_part() {
            whole = Some(track);
            break;
        }
    }
    let track = whole.expect("a song that is a file");
    let folder = Scratch::new();
    ours.save(&track, &target(folder.path()), &ResolveOptions::default())
        .await
        .expect("it is saved");
    ours.sign_out().await.expect("signed out");
    check_members_only(&ours.provider, credentials.clone(), &track.id).await;
    check_account(&ours.provider, credentials, &track.id).await;
}

#[tokio::test]
async fn it_says_what_signing_in_takes_and_which_parts_its_library_has() {
    let server = Server::start().await;
    let ours = ours();
    // Said with nothing asked of any server: the window draws from it
    // before anyone has signed in.
    assert_eq!(
        ours.server_sign_in(),
        ServerSignIn {
            user: Needed::Optional,
            password: Needed::Optional,
            password_kept: true,
        }
    );
    let listed = ours.library_sections();
    assert_eq!(
        listed,
        [
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Liked,
        ]
    );
    assert_eq!(ours.categories_name(), None);
    assert!(server.take("serverstatus").is_empty());

    // Each part it lists opens, and each it leaves out is one the
    // server does not have.
    ours.sign_in(server.credentials()).await.expect("signed in");
    for section in LibrarySection::ALL {
        let opened = ours.library(section).await;
        assert_eq!(
            opened.is_ok(),
            listed.contains(&section),
            "{section:?}: {opened:?}"
        );
    }
}

#[tokio::test]
async fn an_open_server_is_sent_and_leaves_behind_no_password() {
    let server = Server::open().await;
    let ours = ours();
    let empty = Credentials::Server {
        address: server.address.clone(),
        username: String::new(),
        password: String::new(),
    };
    // With the two left empty, and with something typed there.
    for given in [empty, server.credentials()] {
        let account = ours.sign_in(given).await.expect("it signs in");
        assert_eq!(account.name, "127.0.0.1");
        let kept = kept(&ours.secrets).await;
        assert_eq!(kept, json!({ "address": format!("{}/", server.address) }));
    }
    let stream = stream(&ours, &track_id(&server, 1)).await;
    assert!(stream.headers.is_empty());
    // The stand-in fails the test for any header it did not ask for.
    ours.home().await.expect("it opens");

    // It is given a password later. That is a sign-in that has run out.
    server.set_password(PASSWORD);
    let error = ours.home().await.expect_err("refused");
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(ours.auth_state().await, AuthState::Expired);
}

#[tokio::test]
async fn a_password_is_kept_for_the_next_run_and_goes_in_the_header() {
    let server = Server::start().await;
    let ours = ours();
    let account = ours.sign_in(server.credentials()).await.expect("signed in");
    assert_eq!(account.name, "robin");
    assert_eq!(
        kept(&ours.secrets).await,
        json!({ "address": format!("{}/", server.address),
            "login": { "username": "robin", "password": PASSWORD } })
    );
    let asked = server.take("serverstatus");
    let sent: Vec<Option<&str>> = asked.iter().map(|s| s.authorization.as_deref()).collect();
    assert_eq!(sent, [None, Some(basic(PASSWORD).as_str())]);

    // The next run takes it up, and asks the server once whether it holds.
    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    for _ in 0..3 {
        assert_eq!(
            next.auth_state().await,
            AuthState::SignedIn(account.clone())
        );
    }
    assert_eq!(server.take("serverstatus").len(), 1);

    next.sign_out().await.expect("it signs out");
    assert_eq!(next.auth_state().await, AuthState::SignedOut);
    assert_eq!(ours.secrets.load(PROVIDER_ID).await, Ok(None));
}

#[tokio::test]
async fn a_refused_sign_in_says_why_and_keeps_nothing() {
    let server = Server::start().await;
    let ours = ours();
    let refused = async |username: &str, password: &str| {
        let given = Credentials::Server {
            address: server.address.clone(),
            username: username.into(),
            password: password.into(),
        };
        let error = ours.sign_in(given).await.expect_err("refused").to_string();
        assert!(!password.contains("hunter2") || !error.contains(password));
        assert_eq!(ours.auth_state().await, AuthState::SignedOut);
        assert_eq!(ours.secrets.load(PROVIDER_ID).await, Ok(None));
        error
    };
    assert!(refused("robin", "hunter2").await.contains("does not take"));
    // What a password means here is said before one is taken.
    for (username, password) in [("", ""), ("robin", ""), ("", "hunter2")] {
        let error = refused(username, password).await;
        assert!(error.contains("keeps the password itself"), "{error}");
    }
    assert!(refused("ro:bin", "hunter2").await.contains("colon"));
}

#[tokio::test]
async fn the_address_is_looked_at_before_anything_is_sent() {
    let server = Server::start().await;
    let ours = ours();
    // With no scheme, https is tried and http taken for this computer.
    let bare = server.address.trim_start_matches("http://");
    ours.sign_in(credentials(&format!("{bare}/material/#/home"), PASSWORD))
        .await
        .expect("it signs in");
    assert_eq!(
        kept(&ours.secrets).await["address"],
        format!("{}/", server.address)
    );
    for address in [
        "ftp://music.example",
        "",
        "https://robin:hunter2@127.0.0.1",
        &format!("{}/nowhere", Server::open().await.address),
    ] {
        let error = ours.sign_in(credentials(address, PASSWORD)).await;
        let error = error.expect_err("refused").to_string();
        assert!(!error.contains("hunter2") && !error.contains(PASSWORD));
    }
}

#[tokio::test]
async fn a_password_does_not_cross_the_internet_in_the_open() {
    // One that would send it there from what is kept, a file someone has
    // edited for one, takes nothing up.
    let text = json!({ "address": "http://music.example/",
        "login": { "username": "robin", "password": PASSWORD } })
    .to_string();
    let secrets = Arc::new(MemorySecrets::new());
    secrets.save(PROVIDER_ID, &text).await.expect("it saves");
    let provider = LyrionProvider::new(secrets, None).expect("a provider");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    let error = provider.home().await.expect_err("nobody is signed in");
    assert!(matches!(error, ProviderError::AuthRequired), "{error:?}");
}

/// A server that sends everyone on to `to`, and notes what it was asked.
async fn one_that_redirects(to: String) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen = read(&mut stream).await.ok().flatten();
            noted.lock().expect("held by no panic").extend(seen);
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
async fn no_password_goes_where_a_server_points() {
    let server = Server::start().await;
    let nothing_sent = |asked: &Arc<Mutex<Vec<Seen>>>| {
        let asked = asked.lock().expect("no panic");
        !asked.is_empty() && asked.iter().all(|seen| seen.authorization.is_none())
    };
    let ours = ours();
    // Under another host's name, with https and without, and on another
    // port of the same one.
    let elsewhere = server.address.replace("127.0.0.1", "localhost");
    let port = server.address.rsplit(':').next().expect("a port");
    for (to, named) in [
        (elsewhere.clone(), "another host, localhost."),
        (
            elsewhere.replace("http:", "https:"),
            "another host, localhost.",
        ),
        (server.address.clone(), &format!("port {port} of the same")),
    ] {
        let (address, asked) = one_that_redirects(format!("{to}/jsonrpc.js?key=1")).await;
        let error = ours.sign_in(credentials(&address, PASSWORD)).await;
        let error = error.expect_err("refused").to_string();
        assert!(error.contains(named), "{error}");
        assert!(!error.contains("jsonrpc") && !error.contains("key"));
        assert!(server.world().seen.is_empty());
        assert!(nothing_sent(&asked));
    }

    // On the same host it is followed first and signed in to there.
    let old = format!("{}/old", server.address);
    ours.sign_in(credentials(&old, PASSWORD))
        .await
        .expect("it signs in");
    let seen = server.world().seen.clone();
    let mut sent = seen.iter().map(|seen| &seen.authorization);
    assert!(sent.by_ref().take(2).all(Option::is_none));
    assert!(sent.all(Option::is_some));
    assert_eq!(
        kept(&ours.secrets).await["address"],
        format!("{}/", server.address)
    );

    // A server that starts to redirect later is not followed at all.
    let (address, _) = one_that_redirects(format!("{}/jsonrpc.js", server.address)).await;
    let mut text = kept(&ours.secrets).await;
    text["address"] = json!(address);
    let secrets = Arc::new(MemorySecrets::new());
    let text = text.to_string();
    secrets.save(PROVIDER_ID, &text).await.expect("it saves");
    server.world().seen.clear();
    let next = LyrionProvider::new(secrets, None).expect("a provider");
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

    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    let error = next.home().await.expect_err("nothing there");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    assert!(!format!("{error} {error:?}").contains("127.0.0.1"));
}

#[tokio::test]
async fn a_changed_password_is_an_expired_sign_in() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.set_password("another");
    let error = ours.library(LibrarySection::Albums).await;
    assert!(matches!(error, Err(ProviderError::AuthExpired)));
    assert_eq!(ours.auth_state().await, AuthState::Expired);
    assert!(matches!(ours.home().await, Err(ProviderError::AuthExpired)));

    // So it is found to be on the next start.
    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    assert_eq!(next.auth_state().await, AuthState::Expired);
    next.sign_in(credentials(&server.address, "another"))
        .await
        .expect("it signs in again");
    next.home().await.expect("it works again");
}

/// Changes the password and signs in with the new one while the answer to
/// a request about something is held back.
async fn sign_in_meanwhile<T>(
    server: &Server,
    provider: &LyrionProvider,
    password: &str,
    about: &str,
    asking: impl Future<Output = T>,
) -> T {
    let held = server.hold(about);
    let meanwhile = async {
        held.asked.notified().await;
        server.set_password(password);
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
    let error = sign_in_meanwhile(&server, &ours, "another", "playlists", asking)
        .await
        .expect_err("refused");
    // Not that the sign-in has run out: that would be taken to be about
    // the one there is now.
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    assert!(error.to_string().contains("sign-in changed"), "{error}");
    assert!(matches!(ours.auth_state().await, AuthState::SignedIn(_)));
    ours.home().await.expect("it is signed in");

    // The same for a song's file, whose reply comes another way.
    let folder = Scratch::new();
    let (track, target) = (plain_track(&server, 1), target(folder.path()));
    let options = ResolveOptions::default();
    let saving = ours.save(&track, &target, &options);
    let error = sign_in_meanwhile(&server, &ours, "a third", "download", saving)
        .await
        .expect_err("refused");
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    assert!(matches!(ours.auth_state().await, AuthState::SignedIn(_)));

    // Nor when the user has signed out meanwhile.
    let held = server.hold("playlists");
    let leaving = async {
        held.asked.notified().await;
        server.set_password("a fourth");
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
    server.set_password("another");
    let held = server.hold("playlists");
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
    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    let asking = next.auth_state();
    let state = sign_in_meanwhile(&server, &next, "another", "serverstatus", asking).await;
    assert!(matches!(state, AuthState::SignedIn(_)), "{state:?}");
    next.home().await.expect("it is signed in");

    // Signed out meanwhile, it does not answer with who was there.
    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    let held = server.hold("serverstatus");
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
    let shelves: Vec<&str> = found.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(shelves, ["Songs", "Albums"]);
    let track = found.tracks().next().expect("a track");
    assert_eq!(track.title, "Tide Table 2");
    assert_eq!(track.artist_line(), "The Paper Boats");
    assert_eq!(track.duration, Some(Duration::from_millis(180_500)));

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

    // What the server would run on its database does not reach it as that;
    // the stand-in fails the test if it does.
    for text in ["sql=1=1", " SQL=(select 1)", "\nsql=x"] {
        ours.search(&SearchQuery::new(text)).await.expect("ok");
    }
    let asked = server.take("titles");
    assert_eq!(asked[1].get("search"), Some("sql (select 1)"));
}

#[tokio::test]
async fn opens_an_album_an_artist_and_a_playlist() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;

    let (album, tracks) = ours.album(&id("l3")).await.expect("it opens");
    assert_eq!((album.title.as_str(), album.year), ("Low Tide", Some(2019)));
    assert_eq!(tracks.len(), 5);

    let (artist, page) = ours.artist(&id("a5")).await.expect("it opens");
    assert_eq!(artist.name, "The Paper Boats");
    let shelves: Vec<&str> = page.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(shelves, ["Songs", "Albums"]);

    let (theirs, _) = ours.playlist(&list_id(THEIRS)).await.expect("it opens");
    assert!(!theirs.editable);
    let (mine, tracks) = ours.playlist(&list_id(MIXED)).await.expect("it opens");
    assert!(mine.editable);
    // What a plugin has from elsewhere cannot be played from here.
    assert_eq!((tracks.len(), mine.track_count), (3, Some(3)));

    let track = |raw: &str| {
        let id: TrackId = id(raw);
        let ours = &ours;
        async move { ours.track(&id).await.map(|_| ()) }
    };
    for error in [
        ours.album(&id("l99")).await.map(|_| ()),
        ours.album(&id("a5")).await.map(|_| ()),
        ours.album(&id("l3/../1")).await.map(|_| ()),
        ours.artist(&id("a99")).await.map(|_| ()),
        ours.playlist(&id("p99")).await.map(|_| ()),
        track("t99-00000000").await,
        track("t1").await,
        track("t1 search:x").await,
    ] {
        assert!(
            matches!(error, Err(ProviderError::NotFound(_))),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_number_that_has_come_to_mean_another_song_is_not_found() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let kelp = track_id(&server, 1);
    ours.track(&kelp).await.expect("it is there");
    // Scanned afresh, the server has another song under the number.
    server.world().folder = "file:///elsewhere".into();
    let options = ResolveOptions::default();
    let folder = Scratch::new();
    for error in [
        ours.track(&kelp).await.map(|_| ()),
        ours.playback(&kelp, &options).await.map(|_| ()),
        ours.lyrics(&kelp).await.map(|_| ()),
        ours.rate(&kelp, LikeStatus::Liked).await,
        ours.save(&plain(kelp.clone()), &target(folder.path()), &options)
            .await
            .map(|_| ()),
    ] {
        assert!(
            matches!(error, Err(ProviderError::NotFound(_))),
            "{error:?}"
        );
    }
    // A file that never comes was not asked for.
    assert!(server.take("download").is_empty());
}

#[tokio::test]
async fn a_long_library_is_read_in_parts_and_not_without_end() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    // Without covers, which are not what this is about.
    let plain = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    for (section, about) in [
        (LibrarySection::Tracks, "titles"),
        (LibrarySection::Albums, "albums"),
    ] {
        server.world().songs = 1_100;
        server.world().seen.clear();
        assert_eq!(plain.library(section).await.expect("opens").len(), 1_100);
        let asked = server.take(about);
        let starts: Vec<usize> = asked.iter().map(|seen| seen.part().0).collect();
        assert_eq!(starts, [0, 500, 1_000]);

        server.world().songs = 5_000;
        let items = plain.library(section).await.expect("opens");
        assert_eq!(items.len(), MOST_OF_LIBRARY);
        assert_eq!(server.take(about).len(), MOST_OF_LIBRARY / PAGE);
    }
}

#[tokio::test]
async fn a_like_is_a_favourite_and_a_dislike_takes_it_back() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let (kelp, url) = (track_id(&server, 1), server.world().url(1));
    let now = async || ours.track(&kelp).await.expect("a track").like;
    for status in [LikeStatus::Disliked, LikeStatus::Indifferent] {
        // Twice makes it a favourite once.
        for _ in 0..2 {
            ours.rate(&kelp, LikeStatus::Liked).await.expect("ok");
        }
        assert_eq!(server.world().favourites, std::slice::from_ref(&url));
        assert_eq!(now().await, LikeStatus::Liked);
        let liked = ours.library(LibrarySection::Liked).await.expect("ok");
        // Neither the folder nor the radio station is a song.
        assert_eq!(titles(&liked), ["Kelp Garden"]);
        ours.rate(&kelp, status).await.expect("ok");
        assert_eq!(now().await, LikeStatus::Indifferent);
    }

    // Other programs put them in folders, and more than once.
    {
        let mut world = server.world();
        world.in_folder = vec![world.url(2), world.url(1)];
        world.favourites = vec![world.url(1), world.url(1), world.url(3), FOREIGN.into()];
        world.favourites.push("file:///music/gone.flac".into());
    }
    let liked = ours.library(LibrarySection::Liked).await.expect("ok");
    let mut found = titles(&liked);
    found.sort_unstable();
    assert_eq!(found, ["Kelp Garden", "Tide Table 2", "Tide Table 3"]);
    assert!(
        liked
            .iter()
            .all(|item| matches!(item, Item::Track(track) if track.like == LikeStatus::Liked))
    );
    ours.rate(&kelp, LikeStatus::Indifferent).await.expect("ok");
    let world = server.world();
    assert!(!world.favourites.contains(&url) && !world.in_folder.contains(&url));
    assert_eq!(world.favourites.len(), 3, "and nothing else went");
}

#[tokio::test]
async fn a_like_made_while_the_favourites_are_read_is_not_lost() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let (kelp, tide) = (track_id(&server, 1), track_id(&server, 2));
    let first = server.world().url(2);
    server.world().favourites = vec![first];
    // The list has been read, and the folder in it has not.
    let list = server.hold("favorites");
    let meanwhile = async {
        list.asked.notified().await;
        let folder = server.hold("favorites");
        list.answer.notify_one();
        folder.asked.notified().await;
        ours.rate(&kelp, LikeStatus::Liked).await.expect("ok");
        ours.rate(&tide, LikeStatus::Indifferent).await.expect("ok");
        folder.answer.notify_one();
    };
    let (page, ()) = tokio::join!(ours.library(LibrarySection::Tracks), meanwhile);
    page.expect("the songs");
    let now = async |id| ours.track(id).await.expect("a track").like;
    assert_eq!(now(&kelp).await, LikeStatus::Liked);
    assert_eq!(now(&tide).await, LikeStatus::Indifferent);
}

#[tokio::test]
async fn a_server_without_favourites_still_shows_its_songs() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().lacks.insert("favorites".into());
    let (_, tracks) = ours.album(&id("l3")).await.expect("it opens");
    assert!(tracks.iter().all(|t| t.like == LikeStatus::Indifferent));
    // It is asked once, and not again for every page.
    ours.album(&id("l3")).await.expect("it opens");
    assert_eq!(server.take("favorites").len(), 1);
    let error = ours.library(LibrarySection::Liked).await;
    let error = error.expect_err("it has none").to_string();
    assert!(error.contains("could not do that"), "{error}");
}

#[tokio::test]
async fn edits_a_playlist() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let (mixed, theirs) = (list_id(MIXED), list_id(THEIRS));
    let url = |number| server.world().url(number);
    let kelp = [track_id(&server, 1)];
    ours.library(LibrarySection::Playlists).await.expect("ok");

    // It is on there twice, and goes from both places and no other.
    ours.playlist_remove(&mixed, &kelp).await.expect("removed");
    assert_eq!(server.list(MIXED), [FOREIGN.to_owned(), url(2)]);
    let two = [track_id(&server, 3), track_id(&server, 1)];
    ours.playlist_add(&mixed, &two).await.expect("added");
    assert_eq!(
        server.list(MIXED),
        [FOREIGN.to_owned(), url(2), url(3), url(1)]
    );
    ours.playlist_edit(&mixed, Some(" Renamed "), Some(" Words "))
        .await
        .expect("renamed");
    assert_eq!(server.world().playlists[&MIXED].name, "Renamed");
    // It is known by its new name from then on.
    ours.playlist_remove(&mixed, &two).await.expect("removed");
    assert_eq!(server.list(MIXED).len(), 2);
    let error = ours.playlist_edit(&mixed, None, Some("Words")).await;
    assert!(
        error
            .expect_err("no place")
            .to_string()
            .contains("no place")
    );

    // One of another service's.
    for result in [
        ours.playlist_add(&theirs, &kelp).await,
        ours.playlist_remove(&theirs, &kelp).await,
        ours.playlist_edit(&theirs, Some("Mine"), None).await,
        ours.playlist_delete(&theirs).await,
    ] {
        let error = result.expect_err("not to be changed").to_string();
        assert!(error.contains("another service"), "{error}");
    }
    assert_eq!(server.world().playlists[&THEIRS].name, "A stranger's list");
}

#[tokio::test]
async fn a_playlist_is_not_renamed_over_another() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().playlists.insert(
        80,
        List {
            name: "Dear".into(),
            songs: vec!["file:///music/1.flac".into()],
            foreign: false,
        },
    );
    ours.library(LibrarySection::Playlists).await.expect("ok");
    let before = server.world().playlists.len();
    let error = ours
        .playlist_edit(&list_id(MIXED), Some("Dear"), None)
        .await
        .expect_err("refused");
    assert!(
        error.to_string().contains("of that name already"),
        "{error}"
    );
    let new = NewPlaylist {
        title: "Dear".into(),
        ..NewPlaylist::default()
    };
    let error = ours.playlist_create(&new).await.expect_err("refused");
    assert!(
        error.to_string().contains("of that name already"),
        "{error}"
    );
    assert_eq!(server.world().playlists.len(), before);
    assert_eq!(server.list(80).len(), 1);
    // Its own name is no other's.
    ours.playlist_edit(&list_id(80), Some("Dear"), None)
        .await
        .expect("nothing changes");
}

#[tokio::test]
async fn a_playlist_that_is_not_the_one_seen_is_left_alone() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let changed = "have changed";
    // Not seen in this run at all.
    let error = ours.playlist_delete(&list_id(MIXED)).await;
    assert!(error.expect_err("refused").to_string().contains(changed));
    ours.library(LibrarySection::Playlists).await.expect("ok");
    // The number has come to mean another.
    if let Some(list) = server.world().playlists.get_mut(&MIXED) {
        list.name = "Years of work".into();
    }
    let kelp = [track_id(&server, 1)];
    for result in [
        ours.playlist_delete(&list_id(MIXED)).await,
        ours.playlist_edit(&list_id(MIXED), Some("x"), None).await,
        ours.playlist_add(&list_id(MIXED), &kelp).await,
        ours.playlist_remove(&list_id(MIXED), &kelp).await,
    ] {
        let error = result.expect_err("refused").to_string();
        assert!(error.contains(changed), "{error}");
    }
    assert_eq!(server.list(MIXED).len(), 4);
    // Once it has been looked at, it is the one that is meant.
    ours.playlist(&list_id(MIXED)).await.expect("it opens");
    ours.playlist_delete(&list_id(MIXED)).await.expect("gone");
    let error = ours.playlist_delete(&list_id(MIXED)).await;
    assert!(matches!(error, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn makes_a_playlist_and_calls_it_what_the_server_does() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let new = NewPlaylist {
        title: " Evening: tide/list ".into(),
        tracks: vec![track_id(&server, 2), track_id(&server, 1)],
        ..NewPlaylist::default()
    };
    let made = ours.playlist_create(&new).await.expect("made");
    assert_eq!(
        (&*made.title, made.track_count),
        ("Evening  tide list", Some(2))
    );
    let (opened, tracks) = ours.playlist(&made.id).await.expect("it opens");
    assert_eq!(opened, made);
    assert_eq!(tracks[0].title, "Tide Table 2");

    // A song that is not there stops it before anything is made.
    let gone = NewPlaylist {
        title: "Other".into(),
        tracks: vec![id("t99-00000000")],
        ..NewPlaylist::default()
    };
    let before = server.world().playlists.len();
    ours.playlist_create(&gone).await.expect_err("no such song");
    assert_eq!(server.world().playlists.len(), before);

    server.world().keeps_playlists = false;
    let new = NewPlaylist {
        title: "Another".into(),
        ..NewPlaylist::default()
    };
    let error = ours.playlist_create(&new).await.expect_err("it cannot");
    assert!(
        error.to_string().contains("folder for playlists"),
        "{error}"
    );
}

#[tokio::test]
async fn a_part_of_a_longer_file_is_played_as_one_and_nothing_else() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    ours.library(LibrarySection::Playlists).await.expect("ok");
    let part = track_id(&server, PART);
    let stream = stream(&ours, &part).await;
    assert_eq!(
        stream.url,
        format!("{}/music/900/download.mp3?bitrate=320", server.address)
    );
    assert_eq!(stream.codec.as_deref(), Some("mp3"));
    // The server hands out the whole of an MP3 file whatever is asked.
    let error = ours
        .playback(&track_id(&server, MP3_PART), &ResolveOptions::default())
        .await;
    assert!(matches!(error, Err(ProviderError::Unplayable(_))));

    let error = cannot_save(&ours, plain(part.clone())).await.to_string();
    assert!(error.contains("part of a longer file"), "{error}");
    let new = NewPlaylist {
        title: "Halves".into(),
        tracks: vec![part.clone()],
        ..NewPlaylist::default()
    };
    ours.playlist_create(&new).await.expect_err("refused");
    let error = ours
        .playlist_add(&list_id(MIXED), &[track_id(&server, 3), part.clone()])
        .await
        .expect_err("refused");
    assert!(error.to_string().contains("Half 900"), "{error}");
    let long = [track_id(&server, MP3_PART)];
    let error = ours.playlist_add(&list_id(MIXED), &long).await;
    let error = error.expect_err("refused").to_string();
    assert!(error.contains("Half 901 on and on"), "{error}");
    assert!(error.len() < 300 && !error.contains('\n'), "{error}");
    // Nothing was changed on the way there.
    assert_eq!(server.list(MIXED).len(), 4);
    assert!(server.world().spoiled.is_empty());
    // It can be a favourite, which harms nothing.
    ours.rate(&part, LikeStatus::Liked).await.expect("ok");
}

#[tokio::test]
async fn plays_the_file_itself() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    for quality in [AudioQuality::Low, AudioQuality::Normal, AudioQuality::High] {
        let options = ResolveOptions {
            quality,
            ..ResolveOptions::default()
        };
        let found = ours.playback(&track_id(&server, 1), &options).await;
        let Ok(Playback::Stream(stream)) = found else {
            panic!("expected a stream, got {found:?}");
        };
        assert_eq!(stream.url, format!("{}/music/1/download", server.address));
        assert_eq!(stream.headers["Authorization"], basic(PASSWORD));
        assert_eq!(stream.headers.len(), 1);
        assert_eq!(stream.own_server, Some(OwnServer { direct: true }));
        assert_eq!(stream.codec.as_deref(), Some("flac"));
        assert_eq!(stream.bitrate_kbps, Some(900));
        assert_eq!(stream.duration, Some(Duration::from_millis(180_500)));
    }
}

#[tokio::test]
async fn lyrics_are_the_ones_in_the_file() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let words = ours.lyrics(&track_id(&server, 1)).await.expect("an answer");
    let Some(LyricsBody::Synced(lines)) = words.map(|lyrics| lyrics.body) else {
        panic!("the lyrics are timed");
    };
    assert_eq!(lines[1].start, Duration::from_millis(2_500));
    let none = ours.lyrics(&track_id(&server, 2)).await;
    assert_eq!(none.expect("an answer"), None);
}

#[tokio::test]
async fn covers_are_files_of_the_providers_own() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    let (album, tracks) = ours.album(&id("l3")).await.expect("it opens");
    // One for the album and all of its songs.
    assert_eq!(server.take("cover").len(), 1);

    let address = &album.artwork.best_for(96).expect("a cover").url;
    let file = Url::parse(address).expect("an address").to_file_path();
    let file = file.expect("of a file");
    assert_eq!(std::fs::read(&file).expect("it is there"), PICTURE);
    assert!(file.starts_with(ours.scratch.path().join("lyrion/covers")));
    assert!(tracks.iter().all(|track| track.artwork == album.artwork));

    // It is not asked for again, in this run or the next.
    let next = LyrionProvider::new(
        ours.secrets.clone(),
        Some(ours.scratch.path().join("lyrion")),
    )
    .expect("a provider");
    for provider in [&ours.provider, &next] {
        let (again, _) = provider.album(&id("l3")).await.expect("it opens");
        assert_eq!(again.artwork, album.artwork);
    }
    assert!(server.take("cover").is_empty());
}

#[tokio::test]
async fn a_page_opens_without_the_covers_it_cannot_have() {
    let server = Server::start().await;
    // With nowhere to keep them nothing asks for any.
    let ours = signed_in(&server).await;
    let plain = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    let (album, _) = plain.album(&id("l3")).await.expect("it opens");
    assert_eq!(album.artwork, Artwork::default());
    assert!(server.take("cover").is_empty());

    // A server that has had enough is let be, and asked the next time.
    server.world().cover_status = 503;
    let (album, _) = ours.album(&id("l3")).await.expect("it opens");
    assert_eq!(album.artwork, Artwork::default());

    // And one that never sends it is not waited for without end.
    server.world().cover_status = 0;
    let begun = std::time::Instant::now();
    ours.album(&id("l3")).await.expect("it opens");
    assert!(begun.elapsed() < Duration::from_secs(10));

    server.world().cover_status = 200;
    let (album, _) = ours.album(&id("l3")).await.expect("it opens");
    assert_eq!(album.artwork.0.len(), 1);
}

#[tokio::test]
async fn a_cover_that_went_wrong_is_asked_for_again_after_a_while() {
    for (status, comes_back) in [(500, true), (403, true), (404, false)] {
        let server = Server::start().await;
        let ours = signed_in(&server).await;
        let shows = async || {
            let (album, _) = ours.album(&id("l3")).await.expect("it opens");
            album.artwork != Artwork::default()
        };
        server.world().cover_status = status;
        assert!(!shows().await);
        server.world().cover_status = 200;
        server.world().seen.clear();
        assert!(!shows().await, "{status}");
        assert!(server.take("cover").is_empty(), "{status}");

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(10 * 60)).await;
        tokio::time::resume();
        assert_eq!(shows().await, comes_back, "{status}");
    }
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
async fn cannot_save(provider: &LyrionProvider, track: Track) -> ProviderError {
    let folder = Scratch::new();
    let saved = provider
        .save(&track, &target(folder.path()), &ResolveOptions::default())
        .await;
    assert!(within(folder.path()).is_empty(), "something was left");
    saved.expect_err("it cannot be saved")
}

/// A track with nothing to it but its id.
fn plain(id: TrackId) -> Track {
    Track {
        id,
        title: "Kelp Garden".into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        artwork: Artwork::default(),
        explicit: false,
        like: LikeStatus::Indifferent,
    }
}

fn plain_track(server: &Server, number: u64) -> Track {
    plain(track_id(server, number))
}

/// Saves a song from a stand-in and asks for its audio, by an address that
/// is close by only for the choice of the proxy: this computer's own
/// number, written as an IPv6 one. For the test that has a proxy set.
pub(crate) async fn saves_from_where_only_the_wider_rule_reaches() {
    // A password goes over plain http only where `is_close_by` says.
    let server = Server::open().await;
    let address = server.address.replace("127.0.0.1", "[::ffff:7f00:1]");
    let ours = ours();
    ours.sign_in(credentials(&address, ""))
        .await
        .expect("it signs in");
    let folder = Scratch::new();
    let saved = ours
        .save(
            &plain_track(&server, 1),
            &target(folder.path()),
            &ResolveOptions::default(),
        )
        .await
        .expect("it is saved");
    assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
    let stream = stream(&ours, &track_id(&server, 1)).await;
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
    // The quality makes no difference: it is a copy to keep.
    let options = ResolveOptions {
        quality: AudioQuality::Low,
        ..ResolveOptions::default()
    };
    for _ in 0..2 {
        let saved = ours
            .save(&plain_track(&server, 1), &target, &options)
            .await
            .expect("it is saved");
        assert_eq!(saved.audio, folder.path().join("s1.flac"));
        assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
        let cover = saved.cover.expect("a cover");
        assert_eq!(cover, folder.path().join("s1.cover.jpg"));
        assert_eq!(within(folder.path()), ["s1.cover.jpg", "s1.flac"]);
    }
    let seen = std::mem::take(&mut server.world().seen);
    let asked: Vec<&str> = seen.iter().map(Seen::about).collect();
    // The second time the cover is at hand.
    assert_eq!(asked, ["titles", "download", "cover", "titles", "download"]);
    assert_eq!(seen[1].target, "/music/1/download");

    // With nowhere to keep covers there are none.
    let plain = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    let folder = Scratch::new();
    let target = SaveTarget::new(folder.path(), "s2").expect("a target");
    let saved = plain
        .save(&plain_track(&server, 1), &target, &options)
        .await;
    assert_eq!(saved.expect("it is saved").cover, None);
    assert_eq!(within(folder.path()), ["s2.flac"]);
}

#[tokio::test]
async fn a_song_that_does_not_come_whole_leaves_nothing() {
    let server = Server::start().await;
    let mut ours = signed_in(&server).await;
    ours.provider.limits.stall = Duration::from_millis(300);
    let track = || plain_track(&server, 1);

    // One that stops half way, and one that never begins.
    for sends in [Raw::that_hangs(), Raw::that_never_begins()] {
        server.world().sends = sends;
        let error = cannot_save(&ours, track()).await;
        assert!(error.to_string().contains("stopped sending"), "{error}");
        assert!(error.is_transient());
    }

    // One that breaks off before the length it gave.
    let song = song();
    server.world().sends = Raw::new(200, "audio/x-flac", song.len(), &song[..400_000]);
    let error = cannot_save(&ours, track()).await;
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");

    // And one with nothing in it.
    server.world().sends = Raw::new(200, "audio/x-flac", 0, b"");
    let error = cannot_save(&ours, track()).await;
    assert!(error.to_string().contains("empty"), "{error}");
}

#[tokio::test]
async fn a_server_that_sends_too_much_does_not_fill_the_disk_or_the_memory() {
    let server = Server::start().await;
    let mut ours = signed_in(&server).await;
    ours.provider.limits.most = 300_000;
    let song = song();
    // One that says how much is coming, and one that does not and would
    // never be done.
    for sends in [
        Raw::song(),
        Raw {
            head: "HTTP/1.1 200 OK\r\nContent-Type: audio/x-flac\r\n".into(),
            body: song.clone(),
            hangs: true,
        },
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours, plain_track(&server, 1)).await;
        assert!(error.to_string().contains("too large"), "{error}");
    }
    // As much as is allowed is not too much.
    ours.provider.limits.most = song.len() as u64;
    server.world().sends = Raw::song();
    let folder = Scratch::new();
    ours.save(
        &plain_track(&server, 1),
        &target(folder.path()),
        &ResolveOptions::default(),
    )
    .await
    .expect("it is saved");

    // Nor is an answer to a question read without end.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = read(&mut stream).await;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
            while stream.write_all(&[b' '; 65_536]).await.is_ok() {}
        }
    });
    let error = ours.sign_in(credentials(&address, PASSWORD)).await;
    let error = error.expect_err("too much").to_string();
    assert!(error.contains("too long"), "{error}");
}

#[tokio::test]
async fn a_save_that_is_dropped_leaves_nothing() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    server.world().sends = Raw::that_hangs();
    let folder = Scratch::new();
    let (track, target) = (plain_track(&server, 1), target(folder.path()));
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

#[tokio::test]
async fn what_is_not_the_song_is_not_saved_as_one() {
    let server = Server::start().await;
    let ours = signed_in(&server).await;
    for (kind, body) in [
        ("text/html", &b"<html>Welcome</html>"[..]),
        // A page under a song's name, and an answer.
        ("audio/x-flac", b"\r\n<!DOCTYPE html>"),
        ("application/json", b"{\"result\":{}}"),
    ] {
        server.world().sends = Raw::new(200, kind, body.len(), body);
        let error = cannot_save(&ours, plain_track(&server, 1)).await;
        let error = error.to_string();
        assert!(error.contains("other than the song"), "{kind}: {error}");
    }
    for (sends, words) in [
        (Raw::new(403, "text/html", 0, b""), "security settings"),
        (Raw::new(404, "text/html", 0, b""), "not found"),
        (Raw::new(206, "audio/x-flac", 4, b"fLaC"), "206"),
        (Raw::new(503, "text/html", 0, b""), "not ready"),
    ] {
        server.world().sends = sends;
        let error = cannot_save(&ours, plain_track(&server, 1)).await;
        let error = error.to_string();
        assert!(error.contains(words), "{words}: {error}");
    }
    assert!(matches!(ours.auth_state().await, AuthState::SignedIn(_)));
}

#[tokio::test]
async fn neither_a_save_nor_a_cover_goes_where_a_server_points() {
    let (server, elsewhere) = (Server::start().await, Server::start().await);
    let ours = signed_in(&server).await;
    let mut sends = Raw::new(302, "audio/x-flac", 0, b"");
    sends.head += &format!("Location: {}/music/1/download\r\n", elsewhere.address);
    server.world().sends = sends;
    let error = cannot_save(&ours, plain_track(&server, 1)).await;
    assert!(error.to_string().contains("has moved"), "{error}");
    server.world().cover_status = 302;
    let (album, _) = ours.album(&id("l3")).await.expect("it opens");
    assert_eq!(album.artwork, Artwork::default());
    assert!(elsewhere.world().seen.is_empty());
}

#[tokio::test]
async fn only_who_is_signed_in_saves() {
    let server = Server::start().await;
    let error = cannot_save(&ours(), plain_track(&server, 1)).await;
    assert!(matches!(error, ProviderError::AuthRequired), "{error:?}");

    // Found out from the answer that comes in the song's place.
    let ours = signed_in(&server).await;
    server.world().sends = Raw::new(401, "text/html", 0, b"");
    let error = cannot_save(&ours, plain_track(&server, 1)).await;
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
async fn nothing_shown_or_logged_holds_the_password() {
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
    let header = |password: &str| basic(password)["Basic ".len()..].to_owned();
    // As they are typed and as they go over the line.
    let mut secrets: Vec<String> = [PASSWORD, "another one", "sea glass", "hunter2"]
        .iter()
        .flat_map(|password| [(*password).to_owned(), header(password)])
        .collect();

    let given = server.credentials();
    let mut shown = vec![format!("{given:?}")];
    let refused = ours.sign_in(credentials(&server.address, "hunter2")).await;
    shown.push(format!("{refused:?}"));
    shown.push(format!("{:?}", ours.sign_in(given).await));
    let session = ours.session().await.expect("signed in");
    shown.push(format!(
        "{session:?} {:?} {:?}",
        ours.provider, ours.secrets
    ));
    // Covers and all: what is shown here is what the window, MPRIS and
    // the desktop get. None of it leads to the server.
    let kelp = track_id(&server, 1);
    let mut pages = vec![
        format!("{:?}", ours.search(&SearchQuery::new("e")).await),
        format!("{:?}", ours.home().await),
        format!("{:?}", ours.track(&kelp).await),
        format!("{:?}", ours.playlist(&list_id(MIXED)).await),
        format!("{:?}", ours.lyrics(&kelp).await),
        format!("{:?}", ours.rate(&kelp, LikeStatus::Liked).await),
        format!("{:?}", ours.library(LibrarySection::Liked).await),
    ];
    let (album, tracks) = ours.album(&id("l3")).await.expect("it opens");
    assert_eq!(album.artwork.0.len(), 1);
    pages.push(format!("{album:?} {tracks:?}"));
    assert!(pages.iter().all(|page| !page.contains("127.0.0.1")));
    shown.extend(pages);

    // The one place that has to have it, so this is not a test of nothing.
    let stream = stream(&ours, &kelp).await;
    assert!(stream.headers["Authorization"].contains(&secrets[1]));
    assert!(!stream.url.contains(&secrets[1]) && !stream.url.contains("robin"));
    shown.push(format!("{stream:?} {}", stream.url));

    let folder = Scratch::new();
    let saved = ours
        .save(
            &plain_track(&server, 1),
            &target(folder.path()),
            &ResolveOptions::default(),
        )
        .await;
    assert!(saved.as_ref().is_ok_and(|saved| saved.cover.is_some()));
    shown.push(format!("{saved:?}"));

    let mut fail = |error: ProviderError| {
        let source = std::error::Error::source(&error).map(ToString::to_string);
        let words = format!("{error} {error:?} {source:?}");
        for not_said in [SERVERS_WORDS, "127.0.0.1", "jsonrpc", "/music/"] {
            assert!(!words.contains(not_said), "{not_said} is in: {words}");
        }
        shown.push(words);
    };
    // A save that goes wrong, on a server that repeats what it was sent.
    let page = format!("<p>{SERVERS_WORDS} {}</p>", basic(PASSWORD));
    let page = |status| Raw::new(status, "text/html", page.len(), page.as_bytes());
    let mut moved = page(302);
    moved.head += &format!("Location: {}?{}\r\n", stream.url, header(PASSWORD));
    for sends in [
        page(200),
        page(403),
        page(404),
        page(500),
        moved,
        Raw::new(200, "audio/x-flac", 1_000_000, b"fLaC"),
        Raw::that_hangs(),
    ] {
        server.world().sends = sends;
        fail(cannot_save(&ours, plain_track(&server, 1)).await);
    }
    fail(ours.album(&id("l99")).await.expect_err("not there"));
    fail(
        ours.playlist_delete(&list_id(THEIRS))
            .await
            .expect_err("not allowed"),
    );
    // The server hangs up without a word.
    server.world().lacks.insert("albums".into());
    let albums = ours.library(LibrarySection::Albums).await;
    fail(albums.expect_err("no such thing"));
    server.world().lacks.clear();
    server.set_password("another one");
    server.world().sends = Raw::song();
    fail(cannot_save(&ours, plain_track(&server, 1)).await);
    fail(ours.home().await.expect_err("expired"));
    // Refused when the user has signed in afresh.
    let given = credentials(&server.address, "another one");
    ours.sign_in(given).await.expect("it signs in again");
    let asking = ours.library(LibrarySection::Playlists);
    let late = sign_in_meanwhile(&server, &ours, "sea glass", "playlists", asking).await;
    fail(late.expect_err("refused"));
    // And by nobody being there.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let mut away = kept(&ours.secrets).await;
    away["address"] = json!(format!("http://{}", gone.local_addr().expect("one")));
    drop(gone);
    let away = away.to_string();
    ours.secrets.save(PROVIDER_ID, &away).await.expect("saved");
    let next = LyrionProvider::new(ours.secrets.clone(), None).expect("a provider");
    let _ = next.auth_state().await;
    fail(next.home().await.expect_err("nobody there"));
    // Nor is one that would go over the internet in the open.
    let far = Url::parse("http://music.example").expect("an address");
    let login = Login::new("robin".into(), PASSWORD.into()).expect("a login");
    fail(Session::new(far, Some(login)).expect_err("refused"));

    let logged = String::from_utf8(log.0.lock().expect("no panic").clone()).expect("text");
    assert!(logged.contains("albums"), "the command is what is logged");
    assert!(logged.contains("download"), "for a save as well");
    assert!(logged.contains("no longer used"), "and the late refusal");
    shown.push(logged);
    secrets.retain(|secret| !secret.is_empty());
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
    let provider = LyrionProvider::new(Arc::new(NoSecrets), None).expect("a provider");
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
