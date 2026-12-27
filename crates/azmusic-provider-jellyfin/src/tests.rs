// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for a Jellyfin server, or for
//! an Emby one: most tests run against both ([`against_both`]).
//!
//! The stand-in answers in the shapes of Jellyfin's published API
//! description (12.4.0) and Emby's (4.10.2). What an Emby server is asked
//! is held to that description and then put in Jellyfin's words
//! ([`in_jellyfins_words`]), so that one stand-in answers both.
//! The people and the music are made up. It holds
//! the provider to the rules a real server has: a request without the
//! right header is refused, and lists come in the parts asked for.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_model::{Artwork, LyricsBody, SearchFilter};
use azmusic_provider::testkit::{check_account, check_members_only};
use azmusic_provider::{MemorySecrets, OwnServer, SecretError, ServerSignIn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use super::*;

const USER: &str = "0000000000000000000000000000ffff";
const PASSWORD: &str = "correct horse";
const KELP: &str = "0000000000000000000000000a000001";
const ALBUM: &str = "00000000000000000000000000000b01";
const ARTIST: &str = "00000000000000000000000000000c01";
const THEIRS: &str = "00000000000000000000000000000d01";
const MIXED: &str = "00000000000000000000000000000d02";
const FILM: &str = "00000000000000000000000000000e01";

/// Enough of a picture to be taken for one.
const PICTURE: &[u8] = b"\xff\xd8\xff\xe0 a made-up cover";
/// Something a server says that no error may repeat.
const SERVERS_WORDS: &str = "mind the gap";

/// A folder of a test's own, gone when the test is.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-jellyfin-{}-{made}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).expect("a scratch folder");
        Self(path)
    }

    fn path(&self) -> &Path {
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

/// Runs each of these tests against a Jellyfin server and an Emby one.
macro_rules! against_both {
    ($($test:ident),* $(,)?) => {
        mod jellyfin {
            use super::Flavour;
            $(#[tokio::test]
            async fn $test() {
                super::$test(Flavour::Jellyfin).await;
            })*
        }
        mod emby {
            use super::Flavour;
            $(#[tokio::test]
            async fn $test() {
                super::$test(Flavour::Emby).await;
            })*
        }
    };
}

against_both!(
    follows_the_rules_for_a_service_with_members_only,
    signing_in_keeps_the_token_and_not_the_password,
    a_wrong_password_signs_nobody_in,
    the_address_is_looked_at_before_a_password_is_sent,
    no_password_goes_where_a_server_points,
    no_key_goes_where_a_server_points,
    a_server_that_is_away_is_a_network_problem_and_not_a_sign_out,
    a_token_the_server_drops_is_an_expired_sign_in,
    a_late_refusal_says_nothing_about_a_newer_sign_in,
    two_requests_refused_at_once_both_find_the_sign_in_run_out,
    a_kept_sign_in_refused_late_does_not_end_a_newer_one,
    searches,
    opens_an_album_an_artist_and_a_playlist,
    a_long_library_is_read_in_parts_and_not_without_end,
    a_like_is_a_favourite_and_takes_a_dislike_back,
    edits_a_playlist,
    only_a_playlist_of_the_users_is_ever_deleted,
    an_unlisted_playlist_is_made_for_its_owner_alone,
    a_stream_carries_the_token_in_a_header_and_not_in_its_address,
    a_play_is_counted_and_in_the_history,
    a_radio_does_not_begin_with_its_seed,
    signing_out_forgets_and_tells_the_server,
    moving_to_another_server_ends_the_session_on_the_first,
    without_a_keyring_the_sign_in_lasts_until_the_program_ends,
);

/// One request the stand-in was sent, in Jellyfin's words.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: HashMap<String, String>,
    /// The path and query as they came.
    target: String,
    /// Who the request says is asking.
    client: String,
    /// The key, from the header it belongs in.
    key: Option<String>,
    body: Value,
}

/// Holds a request to what Emby's API description says and puts it as
/// Jellyfin has it. `None` for a path that Emby has nothing at.
fn in_jellyfins_words(mut seen: Seen, only_at_the_root: bool) -> Option<Seen> {
    if !only_at_the_root {
        seen.path = seen.path.strip_prefix("/emby")?.to_owned();
    }
    seen.query = seen
        .query
        .into_iter()
        .map(|(name, value)| {
            let mut letters = name.chars();
            let first = letters.next().expect("a name");
            assert!(first.is_ascii_uppercase(), "{name} is not spelled so");
            (
                format!("{}{}", first.to_ascii_lowercase(), letters.as_str()),
                value,
            )
        })
        .collect();
    let path: Vec<&str> = seen.path.trim_matches('/').split('/').collect();
    let path = match (seen.method.as_str(), path.as_slice()) {
        ("GET", ["Users", USER]) => "/Users/Me".into(),
        ("GET", ["Users", USER, "Items", id]) => format!("/Items/{id}"),
        ("POST" | "DELETE", ["Users", USER, "FavoriteItems", id]) => {
            format!("/UserFavoriteItems/{id}")
        }
        ("POST" | "DELETE", ["Users", USER, "Items", id, "Rating"]) => {
            format!("/UserItems/{id}/Rating")
        }
        // What Jellyfin has and Emby has not.
        ("GET", ["Users", "Me"] | ["Items", _]) => return None,
        (_, ["UserFavoriteItems" | "UserItems" | "UserImage", ..]) => return None,
        ("GET", ["Playlists", _, "Users", ..]) => return None,
        ("GET", ["Audio", _, "Lyrics"]) => return None,
        ("POST", ["Playlists", _]) => return None,
        (_, ["Items", _, "Download" | "File"] | ["Sync", ..]) => {
            panic!("Emby sells downloads, so nothing may ask for one")
        }
        ("POST", ["Playlists"]) => {
            assert!(seen.body.is_null(), "a new playlist is in the address");
            let ids: Vec<&str> = seen
                .query
                .get("ids")
                .map(|ids| ids.split(',').collect())
                .unwrap_or_default();
            assert!(ids.len() <= IDS_AT_A_TIME);
            assert_eq!(seen.query["mediaType"], "Audio");
            seen.body = json!({ "Name": seen.query["name"], "Ids": ids });
            seen.path.clone()
        }
        _ => seen.path.clone(),
    };
    seen.path = path;
    Some(seen)
}

struct List {
    name: String,
    owner: bool,
    /// Whether everyone sees it, once someone has said.
    public: Option<bool>,
    /// The place on the playlist, and the track there.
    entries: Vec<(String, String)>,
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
    flavour: Flavour,
    /// Whether an Emby server has its API only where the address leads,
    /// and not under `/emby`, as behind a proxy that adds it.
    only_at_the_root: bool,
    /// What comes for anything under `/emby`, if not the server's answer.
    under_emby: Option<Raw>,
    /// Whether the user is not let in at this time of day.
    out_of_hours: bool,
    /// The status that comes for saying who sees a playlist, if not 200.
    refuses_to_share: Option<u16>,
    /// What comes for every request that is made with a key, if not what
    /// was asked for.
    insists: Option<Raw>,
    /// How many tracks the library holds.
    tracks: usize,
    tokens: BTreeSet<String>,
    signed_in: usize,
    favourites: BTreeSet<String>,
    thumbs: BTreeMap<String, bool>,
    playlists: BTreeMap<String, List>,
    made: usize,
    played: Vec<String>,
    deleted: Vec<String>,
    version: String,
    /// What comes for a track's file, and its album's picture.
    sends: Raw,
    cover: Option<Vec<u8>>,
    /// The path whose next request waits, and what it waits for.
    holds: Option<(String, Arc<Held>)>,
    seen: Vec<Seen>,
}

/// A stand-in server, which goes with the test's runtime.
struct Server {
    address: String,
    world: Arc<Mutex<World>>,
}

impl Server {
    async fn start(flavour: Flavour) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let entry = |place: &str, track: &str| (place.to_owned(), track.to_owned());
        let world = Arc::new(Mutex::new(World {
            flavour,
            only_at_the_root: false,
            under_emby: None,
            out_of_hours: false,
            refuses_to_share: None,
            insists: None,
            tracks: 3,
            tokens: BTreeSet::new(),
            signed_in: 0,
            favourites: BTreeSet::new(),
            thumbs: BTreeMap::new(),
            playlists: BTreeMap::from([
                (
                    THEIRS.to_owned(),
                    List {
                        name: "A stranger's list".into(),
                        owner: false,
                        public: Some(true),
                        entries: vec![entry("p1", KELP)],
                    },
                ),
                (
                    MIXED.to_owned(),
                    List {
                        name: "A mixed bag".into(),
                        owner: true,
                        public: Some(false),
                        entries: vec![
                            entry("p2", KELP),
                            entry("p3", FILM),
                            entry("p4", &track_id(2)),
                            entry("p5", KELP),
                        ],
                    },
                ),
            ]),
            made: 0,
            played: Vec::new(),
            deleted: Vec::new(),
            version: match flavour {
                Flavour::Jellyfin => "12.4.0".into(),
                Flavour::Emby => "4.10.2.0".into(),
            },
            sends: Raw::song(),
            cover: Some(PICTURE.to_vec()),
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

    /// Where its API is.
    fn base(&self) -> String {
        match self.world().flavour {
            Flavour::Jellyfin => self.address.clone(),
            Flavour::Emby => format!("{}/emby", self.address),
        }
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("no test panicked holding it")
    }

    fn credentials(&self) -> Credentials {
        self.credentials_with(PASSWORD)
    }

    fn credentials_with(&self, password: &str) -> Credentials {
        Credentials::Server {
            address: self.address.clone(),
            username: "robin".into(),
            password: password.into(),
        }
    }

    /// Holds back the answer to the next request for a path.
    fn hold(&self, path: &str) -> Arc<Held> {
        let held = Arc::new(Held::default());
        self.world().holds = Some((path.to_owned(), held.clone()));
        held
    }

    /// The requests for a path since the last time any were taken.
    fn take(&self, path: &str) -> Vec<Seen> {
        std::mem::take(&mut self.world().seen)
            .into_iter()
            .filter(|seen| seen.path == path)
            .collect()
    }
}

async fn serve(mut stream: TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let head_end = loop {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        if got == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(&chunk[..got]);
        // Someone is trying https, which this server does not speak.
        if bytes[0] == 0x16 {
            return Ok(());
        }
        if let Some(at) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default().to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    while bytes.len() < head_end + length {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        if got == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(&chunk[..got]);
    }
    let url = Url::parse(&format!("http://stand-in{target}")).expect("a request has a target");
    let (flavour, only_at_the_root) = {
        let world = world.lock().expect("no test panicked holding it");
        (world.flavour, world.only_at_the_root)
    };
    // Where it was before it moved.
    if let Some(now) = target.strip_prefix("/old/") {
        let mut raw = Raw::new(307, "text/plain", 0, b"");
        raw.head += &format!("Location: /{now}\r\n");
        return raw.send(&mut stream).await;
    }
    let instead = world
        .lock()
        .expect("no test panicked holding it")
        .under_emby
        .clone()
        .filter(|_| target.starts_with("/emby/"));
    if let Some(raw) = instead {
        return raw.send(&mut stream).await;
    }
    let header = |name: &str| headers.get(name).cloned();
    let (client, key) = match flavour {
        Flavour::Jellyfin => {
            assert!(headers.keys().all(|name| !name.starts_with("x-emby")));
            let client = header("authorization").unwrap_or_default();
            let key = client
                .split_once("Token=\"")
                .and_then(|(_, rest)| Some(rest.split_once('"')?.0.to_owned()));
            (client, key)
        }
        Flavour::Emby => {
            assert_eq!(header("authorization"), None);
            let client = header("x-emby-authorization").unwrap_or_default();
            assert!(!client.contains("Token") && !client.contains("t0ken"));
            (client, header("x-emby-token"))
        }
    };
    let mut seen = Some(Seen {
        method,
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        target,
        client,
        key,
        body: serde_json::from_slice(&bytes[head_end..]).unwrap_or(Value::Null),
    });
    if flavour == Flavour::Emby {
        seen = seen.and_then(|seen| in_jellyfins_words(seen, only_at_the_root));
    }
    let Some(seen) = seen else {
        return Raw::new(404, "text/plain", 0, b"").send(&mut stream).await;
    };
    let held = {
        let mut world = world.lock().expect("no test panicked holding it");
        world.seen.push(seen.clone());
        world.holds.take_if(|(path, _)| *path == seen.path)
    };
    if let Some((_, held)) = held {
        held.asked.notify_one();
        held.answer.notified().await;
    }
    let raw = world
        .lock()
        .expect("no test panicked holding it")
        .file(&seen);
    if let Some(raw) = raw {
        return raw.send(&mut stream).await;
    }
    let (status, extra, body) = world
        .lock()
        .expect("no test panicked holding it")
        .answer(&seen);
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let reply = format!(
        "HTTP/1.1 {status} Whatever\r\nContent-Type: application/json; charset=utf-8\r\n{extra}\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await?;
    stream.shutdown().await
}

fn track_id(number: usize) -> String {
    format!("{:032x}", 0xa00_0000 + number)
}

type Answer = (u16, String, Value);

fn ok(body: Value) -> Answer {
    (200, String::new(), body)
}

fn status(code: u16) -> Answer {
    (code, String::new(), Value::Null)
}

/// How Emby refuses a user who is not let in at this time of day.
fn out_of_hours() -> Answer {
    let why = "X-Application-Error-Code: ParentalControl\r\n";
    (401, why.into(), Value::Null)
}

impl World {
    fn user_data(&self, id: &str) -> Value {
        let mut data = json!({
            "PlaybackPositionTicks": 0,
            "PlayCount": 0,
            "IsFavorite": self.favourites.contains(id),
            "Played": false,
            "Key": id,
            "ItemId": id,
        });
        // Emby takes a thumbs-down and does not give it back.
        if self.flavour == Flavour::Jellyfin {
            data["Likes"] = json!(self.thumbs.get(id));
        }
        data
    }

    fn track(&self, id: &str) -> Option<Value> {
        let number = usize::from_str_radix(id, 16)
            .ok()?
            .checked_sub(0xa00_0000)?;
        if number == 0 || number > self.tracks {
            return None;
        }
        let name = if id == KELP {
            "Kelp Garden".to_owned()
        } else {
            format!("Tide Table {number}")
        };
        Some(json!({
            "Name": name,
            "ServerId": "5e4f",
            "Id": id,
            "Type": "Audio",
            "MediaType": "Audio",
            "IsFolder": false,
            "RunTimeTicks": 1_800_000_000_i64,
            "ProductionYear": 2019,
            "IndexNumber": number,
            "Album": "Low Tide",
            "AlbumId": ALBUM,
            "AlbumPrimaryImageTag": "a1b2",
            "Artists": ["The Paper Boats"],
            "ArtistItems": [{ "Name": "The Paper Boats", "Id": ARTIST }],
            "AlbumArtist": "The Paper Boats",
            "AlbumArtists": [{ "Name": "The Paper Boats", "Id": ARTIST }],
            "ImageTags": {},
            "UserData": self.user_data(id),
            "MediaSources": [{
                "Id": id,
                "Container": "flac",
                "Bitrate": 900_000,
                "MediaStreams": [
                    { "Codec": "mjpeg", "Type": "EmbeddedImage", "Index": 1 },
                    { "Codec": "flac", "Type": "Audio", "Index": 0 },
                ],
            }],
        }))
    }

    fn item(&self, id: &str) -> Option<Value> {
        match id {
            ALBUM => Some(json!({
                "Name": "Low Tide", "Id": ALBUM, "Type": "MusicAlbum", "IsFolder": true,
                "ProductionYear": 2019, "AlbumArtist": "The Paper Boats",
                // As for someone who looks after the server.
                "CanDelete": true,
                "AlbumArtists": [{ "Name": "The Paper Boats", "Id": ARTIST }],
                "ImageTags": { "Primary": "a1b2" },
            })),
            ARTIST => Some(json!({
                "Name": "The Paper Boats", "Id": ARTIST, "Type": "MusicArtist",
                "ImageTags": {}, "UserData": null,
            })),
            FILM => Some(json!({ "Name": "A film", "Id": FILM, "Type": "Movie" })),
            _ => self.track(id).or_else(|| {
                let list = self.playlists.get(id)?;
                Some(json!({
                    "Name": list.name, "Id": id, "Type": "Playlist", "IsFolder": true,
                    "ChildCount": list.entries.len(), "CanDelete": list.owner,
                    "ImageTags": {},
                }))
            }),
        }
    }

    /// The part of a list that was asked for.
    fn part(seen: &Seen, items: Vec<Value>) -> Answer {
        let number = |name: &str| seen.query.get(name).and_then(|text| text.parse().ok());
        let total = items.len();
        let start = number("startIndex").unwrap_or(0);
        let limit = number("limit").expect("every list is asked for with a limit");
        let items: Vec<Value> = items.into_iter().skip(start).take(limit).collect();
        ok(json!({ "Items": items, "TotalRecordCount": total, "StartIndex": start }))
    }

    /// What comes for a request for a file and not for an answer, once it
    /// is made with the key.
    fn file(&self, seen: &Seen) -> Option<Raw> {
        let path: Vec<&str> = seen.path.trim_matches('/').split('/').collect();
        seen.key.as_ref().filter(|key| self.tokens.contains(*key))?;
        if self.insists.is_some() {
            return self.insists.clone();
        }
        match path.as_slice() {
            ["Items", KELP, "Download"] => Some(self.sends.clone()),
            ["Items", ALBUM, "Images", "Primary"] => Some(match &self.cover {
                Some(cover) => Raw::new(200, "image/jpeg", cover.len(), cover),
                None => Raw::new(404, "text/plain", 0, b""),
            }),
            _ => None,
        }
    }

    fn answer(&mut self, seen: &Seen) -> Answer {
        let path: Vec<&str> = seen.path.trim_matches('/').split('/').collect();
        let query = |name: &str| seen.query.get(name).map(String::as_str);
        match (seen.method.as_str(), path.as_slice()) {
            ("GET", ["System", "Info", "Public"]) => {
                let mut info = json!({
                    "LocalAddress": "http://192.0.2.1:8096",
                    "ServerName": "attic",
                    "Version": self.version,
                    "Id": "5e4f",
                });
                if self.flavour == Flavour::Jellyfin {
                    info["ProductName"] = "Jellyfin Server".into();
                    info["StartupWizardCompleted"] = true.into();
                }
                return ok(info);
            }
            ("POST", ["Users", "AuthenticateByName"]) => {
                let scheme = match self.flavour {
                    Flavour::Jellyfin => "MediaBrowser Client=\"azmusic\"",
                    Flavour::Emby => "Emby Client=\"azmusic\"",
                };
                for part in [scheme, "Device=\"", "DeviceId=\"", "Version=\""] {
                    assert!(seen.client.contains(part), "{part} is missing");
                }
                assert_eq!(seen.key, None);
                if self.out_of_hours {
                    return out_of_hours();
                }
                if seen.body["Username"] != "robin" || seen.body["Pw"] != PASSWORD {
                    return status(401);
                }
                self.signed_in += 1;
                let token = format!("t0ken{}", self.signed_in);
                self.tokens.insert(token.clone());
                return ok(json!({
                    "User": { "Name": "robin", "Id": USER, "PrimaryImageTag": "face" },
                    "AccessToken": token,
                    "ServerId": "5e4f",
                }));
            }
            _ => {}
        }
        let Some(token) = seen.key.clone().filter(|key| self.tokens.contains(key)) else {
            return status(401);
        };
        if self.out_of_hours {
            return out_of_hours();
        }
        match (seen.method.as_str(), path.as_slice()) {
            ("GET", ["Users", "Me"]) => {
                ok(json!({ "Name": "robin", "Id": USER, "PrimaryImageTag": "face" }))
            }
            ("POST", ["Sessions", "Logout"]) => {
                self.tokens.remove(&token);
                status(204)
            }
            ("GET", ["Items"]) => {
                assert_eq!(query("recursive"), Some("true"));
                let ids: Vec<String> = match query("includeItemTypes") {
                    None if query("ids").is_some() => (1..=self.tracks).map(track_id).collect(),
                    Some("Audio") => (1..=self.tracks).map(track_id).collect(),
                    Some("MusicAlbum") => vec![ALBUM.into()],
                    Some("Playlist") => self.playlists.keys().cloned().collect(),
                    other => panic!("nothing asks for {other:?}"),
                };
                let term = query("searchTerm").unwrap_or_default().to_lowercase();
                let items = ids
                    .iter()
                    .filter(|id| {
                        query("isFavorite").is_none() || self.favourites.contains(id.as_str())
                    })
                    .filter(|id| match query("filters") {
                        None => true,
                        Some("IsPlayed") => self.played.contains(id),
                        Some("Dislikes") => self.thumbs.get(id.as_str()) == Some(&false),
                        Some(other) => panic!("nothing filters by {other}"),
                    })
                    .filter(|id| query("ids").is_none_or(|only| only == id.as_str()))
                    .filter(|_| query("parentId").is_none_or(|parent| parent == ALBUM))
                    .filter_map(|id| self.item(id))
                    .filter(|item| {
                        let name = item["Name"].as_str().unwrap_or_default();
                        name.to_lowercase().contains(&term)
                    })
                    .collect();
                Self::part(seen, items)
            }
            ("GET", ["Artists"] | ["Artists", "AlbumArtists"]) => {
                Self::part(seen, self.item(ARTIST).into_iter().collect())
            }
            ("GET", ["Items", id]) => self.item(id).map_or_else(|| status(404), ok),
            ("DELETE", ["Items", id]) => {
                self.deleted.push((*id).to_owned());
                self.playlists.remove(*id);
                status(204)
            }
            ("POST", ["Items", id]) if self.flavour == Flavour::Emby => {
                let before = self.item(id).expect("it is there");
                let list = self.playlists.get_mut(*id).expect("only these are written");
                list.name = seen.body["Name"].as_str().expect("a name").to_owned();
                // Whatever is left out would be lost.
                let mut expected = before;
                expected["Name"] = json!(list.name);
                assert_eq!(seen.body, expected);
                status(200)
            }
            ("POST", ["Items", id, how @ ("MakePublic" | "MakePrivate")])
                if self.flavour == Flavour::Emby =>
            {
                let Some(shared) = self.refuses_to_share else {
                    let list = self.playlists.get_mut(*id).expect("it was made");
                    list.public = Some(*how == "MakePublic");
                    return status(200);
                };
                status(shared)
            }
            ("GET", ["Items", id, "InstantMix"]) => {
                let mut items = vec![self.item(id).expect("a mix is made from an item")];
                items.extend((1..=self.tracks).filter_map(|n| self.item(&track_id(n))));
                Self::part(seen, items)
            }
            (method @ ("POST" | "DELETE"), ["UserFavoriteItems", id]) => {
                if method == "POST" {
                    self.favourites.insert((*id).to_owned());
                } else {
                    self.favourites.remove(*id);
                }
                ok(self.user_data(id))
            }
            (method @ ("POST" | "DELETE"), ["UserItems", id, "Rating"]) => {
                if method == "POST" {
                    let up = query("likes") == Some("true");
                    self.thumbs.insert((*id).to_owned(), up);
                } else {
                    self.thumbs.remove(*id);
                }
                ok(self.user_data(id))
            }
            ("GET", ["Audio", KELP, "Lyrics"]) => ok(json!({
                "Metadata": { "IsSynced": true },
                "Lyrics": [
                    { "Text": "A made-up line", "Start": 10_000_000 },
                    { "Text": "And another", "Start": 25_000_000 },
                ],
            })),
            ("GET", ["Audio", _, "Lyrics"]) => status(404),
            ("POST", ["Sessions", "Playing"]) => {
                let id = seen.body["ItemId"].as_str().expect("an item");
                self.played.push(id.to_owned());
                status(204)
            }
            (_, ["Playlists", ..]) => self.playlist_answer(seen, &path),
            other => panic!("the stand-in knows nothing of {other:?}"),
        }
    }

    fn playlist_answer(&mut self, seen: &Seen, path: &[&str]) -> Answer {
        let query = |name: &str| seen.query.get(name).map(String::as_str);
        if path.len() == 1 {
            assert_eq!(seen.method, "POST");
            let public = seen.body["IsPublic"].as_bool();
            if self.flavour == Flavour::Jellyfin {
                assert!(public.is_some(), "it is always said");
            }
            self.made += 1;
            let id = format!("{:032x}", 0xd10 + self.made);
            let entries = seen.body["Ids"]
                .as_array()
                .expect("ids")
                .iter()
                .enumerate()
                .map(|(at, track)| (format!("m{at}"), track.as_str().expect("an id").to_owned()))
                .collect();
            let list = List {
                name: seen.body["Name"].as_str().expect("a name").to_owned(),
                owner: true,
                public,
                entries,
            };
            self.playlists.insert(id.clone(), list);
            return ok(json!({ "Id": id }));
        }
        let Some(list) = self.playlists.get_mut(path[1]) else {
            return status(404);
        };
        match (seen.method.as_str(), &path[2..]) {
            ("GET", ["Users", USER]) if list.owner => {
                ok(json!({ "UserId": USER, "CanEdit": true }))
            }
            ("GET", ["Users", USER]) => status(403),
            ("GET", ["Items"]) => {
                let entries = list.entries.clone();
                let items = entries
                    .iter()
                    .filter_map(|(place, id)| {
                        let mut item = self.item(id)?;
                        item["PlaylistItemId"] = json!(place);
                        Some(item)
                    })
                    .collect();
                Self::part(seen, items)
            }
            _ if !list.owner => status(403),
            ("POST", []) => {
                // Anything but the name would be changed along with it.
                assert_eq!(seen.body.as_object().map(serde_json::Map::len), Some(1));
                list.name = seen.body["Name"].as_str().expect("a name").to_owned();
                status(204)
            }
            ("POST", ["Items"]) => {
                for id in query("ids").expect("ids").split(',') {
                    let place = format!("a{}", list.entries.len());
                    list.entries.push((place, id.to_owned()));
                }
                status(204)
            }
            ("DELETE", ["Items"]) => {
                let gone: Vec<&str> = query("entryIds").expect("places").split(',').collect();
                list.entries
                    .retain(|(place, _)| !gone.contains(&place.as_str()));
                status(204)
            }
            other => panic!("the stand-in knows nothing of {other:?} on a playlist"),
        }
    }
}

/// A provider that keeps its sign-in in `secrets`.
fn with(flavour: Flavour, secrets: Arc<dyn SecretStore>) -> JellyfinProvider {
    match flavour {
        Flavour::Jellyfin => JellyfinProvider::new(secrets),
        Flavour::Emby => JellyfinProvider::emby(secrets),
    }
    .expect("a provider")
}

fn provider(flavour: Flavour) -> (JellyfinProvider, Arc<MemorySecrets>) {
    let secrets = Arc::new(MemorySecrets::new());
    (with(flavour, secrets.clone()), secrets)
}

async fn signed_in(server: &Server) -> JellyfinProvider {
    let flavour = server.world().flavour;
    let (provider, _) = provider(flavour);
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider
}

fn id<T: std::str::FromStr>(flavour: Flavour, raw: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    format!("{}:{raw}", flavour.id()).parse().expect("an id")
}

async fn kept(flavour: Flavour, secrets: &MemorySecrets) -> String {
    secrets
        .load(flavour.id())
        .await
        .expect("it loads")
        .expect("something is kept")
}

async fn follows_the_rules_for_a_service_with_members_only(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, _) = provider(flavour);
    check_members_only(&provider, server.credentials(), &id(flavour, KELP)).await;
    check_account(&provider, server.credentials(), &id(flavour, KELP)).await;

    // A user name, a password that may be empty, and a key kept in the
    // password's place: what a provider that says nothing is taken for.
    assert_eq!(provider.server_sign_in(), ServerSignIn::default());
    // Each part of the library it lists opens, and each it leaves out
    // is one the server does not have.
    let listed = provider.library_sections();
    assert_eq!(
        listed,
        [
            LibrarySection::Playlists,
            LibrarySection::Tracks,
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Liked,
            LibrarySection::History,
        ]
    );
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    for section in LibrarySection::ALL {
        let opened = provider.library(section).await;
        assert_eq!(
            opened.is_ok(),
            listed.contains(&section),
            "{section:?}: {opened:?}"
        );
    }
}

async fn signing_in_keeps_the_token_and_not_the_password(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, secrets) = provider(flavour);
    let account = provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    assert_eq!(account.name, "robin");
    let face = match flavour {
        Flavour::Jellyfin => format!("UserImage?userId={USER}&tag=face"),
        Flavour::Emby => format!("Users/{USER}/Images/Primary?Tag=face"),
    };
    assert_eq!(
        account.avatar_url,
        Some(format!("{}/{face}", server.base()))
    );
    let text = kept(flavour, &secrets).await;
    assert!(text.contains("t0ken1"));
    assert!(!text.contains(PASSWORD));

    // The next run takes it up, and asks the server once whether it holds.
    server.world().seen.clear();
    let next = with(flavour, secrets.clone());
    for _ in 0..3 {
        assert_eq!(
            next.auth_state().await,
            AuthState::SignedIn(account.clone())
        );
    }
    assert_eq!(server.take("/Users/Me").len(), 1);
    next.home().await.expect("signed in");

    // The same installation signs in again under the same device id.
    next.sign_in(server.credentials())
        .await
        .expect("it signs in");
    let seen = server.take("/Users/AuthenticateByName");
    let device: Value = serde_json::from_str(&text).expect("JSON");
    let device = device["device_id"].as_str().expect("a device id");
    assert_eq!(device.len(), 32);
    assert!(seen[0].client.contains(&format!("DeviceId=\"{device}\"")));
}

async fn a_wrong_password_signs_nobody_in(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, secrets) = provider(flavour);
    let error = provider
        .sign_in(server.credentials_with("hunter2"))
        .await
        .expect_err("refused")
        .to_string();
    assert!(error.contains("user name and password"), "{error}");
    assert!(!error.contains("hunter2"));
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(secrets.load(flavour.id()).await, Ok(None));
}

async fn the_address_is_looked_at_before_a_password_is_sent(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, _) = provider(flavour);
    let port = server.address.rsplit(':').next().expect("a port");

    // With no scheme, https is tried and http taken for this computer.
    let with = |address: String| Credentials::Server {
        address,
        username: " robin ".into(),
        password: PASSWORD.into(),
    };
    provider
        .sign_in(with(format!("127.0.0.1:{port}/")))
        .await
        .expect("it signs in");

    for address in ["ftp://music.example", "", "https://robin:hunter2@127.0.0.1"] {
        let error = provider
            .sign_in(with(address.into()))
            .await
            .expect_err("refused")
            .to_string();
        assert!(!error.contains("hunter2"));
    }

    server.world().seen.clear();
    let (old, oldest) = match flavour {
        Flavour::Jellyfin => ("10.8.13", "10.9"),
        Flavour::Emby => ("3.5.3.0", "4.1"),
    };
    server.world().version = old.into();
    let error = provider
        .sign_in(server.credentials())
        .await
        .expect_err("too old");
    assert!(error.to_string().contains(oldest), "{error}");
    assert!(server.take("/Users/AuthenticateByName").is_empty());

    // Something that is there and is not the server looked for.
    let error = provider
        .sign_in(with(format!("{}/nowhere", server.address)))
        .await
        .expect_err("not a server");
    let words = format!("no {} server", flavour.name());
    assert!(error.to_string().contains(&words), "{error}");
}

/// A server that sends everyone on to `to`.
async fn one_that_redirects(to: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut bytes = [0; 4096];
            let _ = stream.read(&mut bytes).await;
            let reply = format!(
                "HTTP/1.1 307 Moved\r\nLocation: {to}\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    address
}

async fn no_password_goes_where_a_server_points(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, secrets) = provider(flavour);
    let with = |address: String| Credentials::Server {
        address,
        username: "robin".into(),
        password: PASSWORD.into(),
    };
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
        let address = one_that_redirects(format!("{to}/System/Info/Public?key=1")).await;
        let error = provider.sign_in(with(address)).await;
        let error = error.expect_err("refused").to_string();
        assert!(error.contains(named), "{error}");
        assert!(!error.contains("System") && !error.contains("key"));
        assert!(server.world().seen.is_empty());
    }

    // On the same host it is followed first and signed in to there.
    let old = format!("{}/old", server.address);
    provider.sign_in(with(old)).await.expect("it signs in");
    let kept = kept(flavour, &secrets).await;
    assert!(kept.contains(&server.base()) && !kept.contains("/old"));
}

async fn a_server_that_is_away_is_a_network_problem_and_not_a_sign_out(flavour: Flavour) {
    let (provider, secrets) = provider(flavour);
    let server = Server::start(flavour).await;
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    // Nothing listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", gone.local_addr().expect("an address"));
    drop(gone);
    let text = kept(flavour, &secrets)
        .await
        .replace(&server.address, &address);
    secrets.save(flavour.id(), &text).await.expect("it saves");

    let next = with(flavour, secrets);
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    let error = next.home().await.expect_err("nothing there");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("127.0.0.1") && !shown.contains("t0ken"));
}

async fn a_token_the_server_drops_is_an_expired_sign_in(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, secrets) = provider(flavour);
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    server.world().tokens.clear();
    let error = provider
        .library(LibrarySection::Tracks)
        .await
        .expect_err("refused");
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(provider.auth_state().await, AuthState::Expired);
    assert!(matches!(
        provider.home().await,
        Err(ProviderError::AuthExpired)
    ));

    // So it is found to be on the next start.
    let next = with(flavour, secrets);
    assert_eq!(next.auth_state().await, AuthState::Expired);

    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in again");
    provider.home().await.expect("it works again");
}

/// Signs in again while the answer to a request for `path` is held back,
/// and has every earlier key refused by the time it comes.
async fn sign_in_meanwhile<T>(
    server: &Server,
    provider: &JellyfinProvider,
    path: &str,
    asking: impl Future<Output = T>,
) -> T {
    let held = server.hold(path);
    let meanwhile = async {
        held.asked.notified().await;
        server.world().tokens.clear();
        let account = provider.sign_in(server.credentials()).await;
        account.expect("it signs in again");
        held.answer.notify_one();
    };
    tokio::join!(asking, meanwhile).0
}

async fn a_late_refusal_says_nothing_about_a_newer_sign_in(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let asking = provider.library(LibrarySection::Tracks);
    let error = sign_in_meanwhile(&server, &provider, "/Items", asking)
        .await
        .expect_err("refused");
    // Not that the sign-in has run out: that would be taken to be about
    // the one there is now.
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    let words = format!("{} server", flavour.name());
    assert!(error.to_string().contains(&words), "{error}");
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
    provider.home().await.expect("it is signed in");

    // Nor when the user has signed out meanwhile.
    let held = server.hold("/Items");
    let leaving = async {
        held.asked.notified().await;
        provider.sign_out().await.expect("it signs out");
        held.answer.notify_one();
    };
    let (answer, ()) = tokio::join!(provider.library(LibrarySection::Tracks), leaving);
    let error = answer.expect_err("refused");
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
}

async fn two_requests_refused_at_once_both_find_the_sign_in_run_out(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    server.world().tokens.clear();
    let held = server.hold("/Items");
    let other = async {
        held.asked.notified().await;
        let error = provider.library(LibrarySection::Tracks).await;
        held.answer.notify_one();
        error
    };
    let (late, first) = tokio::join!(provider.library(LibrarySection::Tracks), other);
    assert!(matches!(first, Err(ProviderError::AuthExpired)));
    assert!(matches!(late, Err(ProviderError::AuthExpired)));
}

async fn a_kept_sign_in_refused_late_does_not_end_a_newer_one(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (first, secrets) = provider(flavour);
    let account = first
        .sign_in(server.credentials())
        .await
        .expect("signed in");
    let next = with(flavour, secrets);
    server.take("");
    let state = sign_in_meanwhile(&server, &next, "/Users/Me", next.auth_state()).await;
    assert_eq!(state, AuthState::SignedIn(account.clone()));
    assert_eq!(server.take("/Users/Me").len(), 1, "it is asked once");
    assert_eq!(next.auth_state().await, AuthState::SignedIn(account));
    next.home().await.expect("it is signed in");
}

async fn searches(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let found = provider
        .search(&SearchQuery::new("tide"))
        .await
        .expect("it searches");
    let titles: Vec<&str> = found.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Songs", "Albums", "Artists"]);
    let track = found.tracks().next().expect("a track");
    assert_eq!(track.title, "Tide Table 2");
    assert_eq!(track.artist_line(), "The Paper Boats");
    assert_eq!(track.duration, Some(std::time::Duration::from_secs(180)));

    server.world().seen.clear();
    let only = SearchQuery {
        text: "mixed".into(),
        filter: Some(SearchFilter::Playlists),
    };
    let found = provider.search(&only).await.expect("it searches");
    assert_eq!(found.shelves.len(), 1);
    // Nothing else was asked for.
    assert_eq!(server.world().seen.len(), 1);

    let nothing = provider.search(&SearchQuery::new("  ")).await;
    assert_eq!(nothing.expect("an answer"), SearchResults::default());
}

async fn opens_an_album_an_artist_and_a_playlist(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;

    let (album, tracks) = provider.album(&id(flavour, ALBUM)).await.expect("it opens");
    assert_eq!((album.title.as_str(), album.year), ("Low Tide", Some(2019)));
    assert_eq!(tracks.len(), 3);
    let cover = &album.artwork.best_for(500).expect("a cover").url;
    assert!(cover.starts_with(&format!("{}/Items/{ALBUM}/Images/Primary", server.base())));
    assert!(!cover.contains("t0ken"));

    let (artist, page) = provider
        .artist(&id(flavour, ARTIST))
        .await
        .expect("it opens");
    assert_eq!(artist.name, "The Paper Boats");
    let titles: Vec<&str> = page.shelves.iter().map(|s| s.title.as_str()).collect();
    match flavour {
        Flavour::Jellyfin => assert_eq!(titles, ["Songs", "Albums", "Appears on"]),
        // Asked for whom an album is by and who is on it, the server gives
        // this one twice.
        Flavour::Emby => assert_eq!(titles, ["Songs", "Albums"]),
    }

    let (theirs, _) = provider
        .playlist(&id(flavour, THEIRS))
        .await
        .expect("it opens");
    assert!(!theirs.editable);
    let (mine, tracks) = provider
        .playlist(&id(flavour, MIXED))
        .await
        .expect("it opens");
    assert!(mine.editable);
    // The film on it is not music.
    assert_eq!(tracks.len(), 3);

    // An id of the wrong kind is not found, nor is one that is no id.
    for error in [
        provider.album(&id(flavour, ARTIST)).await.err(),
        provider.album(&id(flavour, "../Users/Me")).await.err(),
        provider.album(&id(flavour, &track_id(99))).await.err(),
    ] {
        assert!(matches!(error, Some(ProviderError::NotFound(_))));
    }
}

async fn a_long_library_is_read_in_parts_and_not_without_end(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    server.world().tracks = 450;
    server.world().seen.clear();
    let items = provider
        .library(LibrarySection::Tracks)
        .await
        .expect("it opens");
    assert_eq!(items.len(), 450);
    let starts: Vec<String> = server
        .take("/Items")
        .iter()
        .map(|seen| seen.query["startIndex"].clone())
        .collect();
    assert_eq!(starts, ["0", "200", "400"]);

    server.world().tracks = 5_000;
    let items = provider
        .library(LibrarySection::Tracks)
        .await
        .expect("it opens");
    assert_eq!(items.len(), MOST_OF_LIBRARY);
    assert_eq!(server.take("/Items").len(), MOST_OF_LIBRARY / PAGE);
}

async fn a_like_is_a_favourite_and_takes_a_dislike_back(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let kelp: TrackId = id(flavour, KELP);
    let now = async || provider.track(&kelp).await.expect("a track").like;

    provider.rate(&kelp, LikeStatus::Liked).await.expect("ok");
    assert_eq!(now().await, LikeStatus::Liked);
    let liked = provider.library(LibrarySection::Liked).await.expect("ok");
    assert_eq!(liked.len(), 1);

    provider
        .rate(&kelp, LikeStatus::Disliked)
        .await
        .expect("ok");
    assert_eq!(server.world().thumbs.get(KELP), Some(&false));
    let shown = match flavour {
        Flavour::Jellyfin => LikeStatus::Disliked,
        // The server does not say.
        Flavour::Emby => LikeStatus::Indifferent,
    };
    assert_eq!(now().await, shown);
    assert!(server.world().favourites.is_empty());

    provider.rate(&kelp, LikeStatus::Liked).await.expect("ok");
    assert!(server.world().thumbs.is_empty());

    // A rating that is no thumbs-down is another client's, and is left.
    server.world().thumbs.insert(KELP.into(), true);
    provider
        .rate(&kelp, LikeStatus::Indifferent)
        .await
        .expect("ok");
    assert_eq!(now().await, LikeStatus::Indifferent);
    assert_eq!(server.world().thumbs.get(KELP), Some(&true));
}

async fn edits_a_playlist(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let mixed: PlaylistId = id(flavour, MIXED);

    // It is on there twice, and goes from both places.
    provider
        .playlist_remove(&mixed, &[id(flavour, KELP)])
        .await
        .expect("it is removed");
    let places = |server: &Server| -> Vec<String> {
        let world = server.world();
        let list = &world.playlists[MIXED];
        list.entries
            .iter()
            .map(|(place, _)| place.clone())
            .collect()
    };
    assert_eq!(places(&server), ["p3", "p4"]);

    // More than fit in one address go in several.
    server.world().tracks = 250;
    server.world().seen.clear();
    let many: Vec<TrackId> = (1..=250).map(|n| id(flavour, &track_id(n))).collect();
    provider.playlist_add(&mixed, &many).await.expect("added");
    assert_eq!(places(&server).len(), 252);
    assert_eq!(server.take(&format!("/Playlists/{MIXED}/Items")).len(), 3);

    provider
        .playlist_edit(&mixed, Some(" Renamed "), None)
        .await
        .expect("renamed");
    assert_eq!(server.world().playlists[MIXED].name, "Renamed");
    provider
        .playlist_edit(&mixed, Some("Again"), Some("Words"))
        .await
        .expect_err("a description cannot be changed");
    assert_eq!(server.world().playlists[MIXED].name, "Renamed");

    // Someone else's.
    let error = provider
        .playlist_add(&id(flavour, THEIRS), &[id(flavour, KELP)])
        .await
        .expect_err("not theirs to change");
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
}

async fn only_a_playlist_of_the_users_is_ever_deleted(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    // The server would delete the files of any of these.
    for not_mine in [ALBUM, KELP, ARTIST, FILM, THEIRS] {
        provider
            .playlist_delete(&id(flavour, not_mine))
            .await
            .expect_err("refused");
    }
    assert!(server.world().deleted.is_empty());
    provider
        .playlist_delete(&id(flavour, MIXED))
        .await
        .expect("deleted");
    assert_eq!(server.world().deleted, [MIXED]);
}

async fn an_unlisted_playlist_is_made_for_its_owner_alone(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    for (privacy, public) in [
        (PlaylistPrivacy::Private, false),
        (PlaylistPrivacy::Unlisted, false),
        (PlaylistPrivacy::Public, true),
    ] {
        let new = NewPlaylist {
            title: "New".into(),
            privacy,
            ..NewPlaylist::default()
        };
        let made = provider.playlist_create(&new).await.expect("made");
        let world = server.world();
        assert_eq!(world.playlists[made.id.raw()].public, Some(public));
    }
}

async fn stream(
    flavour: Flavour,
    provider: &JellyfinProvider,
    quality: AudioQuality,
) -> StreamDescriptor {
    let options = ResolveOptions {
        quality,
        ..ResolveOptions::default()
    };
    match provider.playback(&id(flavour, KELP), &options).await {
        Ok(Playback::Stream(stream)) => stream,
        other => panic!("expected a stream, got {other:?}"),
    }
}

async fn a_stream_carries_the_token_in_a_header_and_not_in_its_address(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    // The query's names in Jellyfin's spelling, whichever server it is for.
    let queried = |stream: &StreamDescriptor| -> HashMap<String, String> {
        let url = Url::parse(&stream.url).expect("an address");
        url.query_pairs()
            .map(|(name, value)| {
                let emby = name.starts_with(|first: char| first.is_ascii_uppercase());
                assert_eq!(emby, flavour == Flavour::Emby, "{name}");
                (name[..1].to_ascii_lowercase() + &name[1..], value.into())
            })
            .collect()
    };
    let file = stream(flavour, &provider, AudioQuality::Normal).await;
    assert!(
        file.url
            .starts_with(&format!("{}/Audio/{KELP}/stream?", server.base()))
    );
    assert_eq!(queried(&file)["static"], "true");
    assert_eq!(queried(&file)["mediaSourceId"], KELP);
    assert_eq!(file.codec.as_deref(), Some("flac"));
    assert_eq!(file.bitrate_kbps, Some(900));
    assert_eq!(file.duration, Some(std::time::Duration::from_secs(180)));

    let small = stream(flavour, &provider, AudioQuality::Low).await;
    assert!(small.url.contains(&format!("/Audio/{KELP}/universal?")));
    // The server is on this computer, which no proxy is asked for.
    for stream in [&file, &small] {
        assert_eq!(stream.own_server, Some(OwnServer { direct: true }));
    }
    let asked = queried(&small);
    assert_eq!(asked["maxStreamingBitrate"], "128000");
    if flavour == Flavour::Emby {
        // What its documentation has as required, but for the key.
        for name in ["userId", "deviceId", "playSessionId"] {
            assert!(!asked[name].is_empty(), "{name}");
        }
        assert_eq!(asked["enableRedirection"], "false");
        let again = stream(flavour, &provider, AudioQuality::Low).await;
        assert_ne!(queried(&again)["playSessionId"], asked["playSessionId"]);
    }

    for stream in [file, small] {
        assert!(!stream.url.contains("t0ken") && !stream.url.contains("api_key"));
        let headers: Vec<&str> = stream.headers.keys().map(String::as_str).collect();
        match flavour {
            Flavour::Jellyfin => {
                assert_eq!(headers, ["Authorization"]);
                assert!(stream.headers["Authorization"].contains("Token=\"t0ken1\""));
            }
            Flavour::Emby => {
                assert_eq!(headers, ["X-Emby-Authorization", "X-Emby-Token"]);
                assert_eq!(stream.headers["X-Emby-Token"], "t0ken1");
            }
        }
        assert!(!format!("{stream:?}").contains("t0ken1"));
    }
    // Nor does any other request put it in the address.
    assert!(
        server
            .world()
            .seen
            .iter()
            .all(|seen| !seen.target.contains("t0ken"))
    );
}

async fn a_play_is_counted_and_in_the_history(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let history = async || {
        let items = provider.library(LibrarySection::History).await;
        items.expect("it opens").len()
    };
    assert_eq!(history().await, 0);
    provider
        .report_played(&id(flavour, KELP))
        .await
        .expect("taken");
    assert_eq!(history().await, 1);
    let home = provider.home().await.expect("it opens");
    let titles: Vec<&str> = home.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Recently added", "Recently played"]);
}

#[tokio::test]
async fn gives_lyrics() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
    let lyrics = provider
        .lyrics(&id(Flavour::Jellyfin, KELP))
        .await
        .expect("an answer");
    let Some(LyricsBody::Synced(lines)) = lyrics.map(|lyrics| lyrics.body) else {
        panic!("the lyrics are timed");
    };
    assert_eq!(lines[1].start, std::time::Duration::from_millis(2500));
    assert_eq!(
        provider
            .lyrics(&id(Flavour::Jellyfin, &track_id(2)))
            .await
            .expect("an answer"),
        None
    );
}

async fn a_radio_does_not_begin_with_its_seed(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let radio = provider.radio(&id(flavour, KELP)).await.expect("a mix");
    assert_eq!(radio.len(), 2);
}

async fn no_key_goes_where_a_server_points(flavour: Flavour) {
    let (server, elsewhere) = (Server::start(flavour).await, Server::start(flavour).await);
    let provider = signed_in(&server).await;
    let mut moved = Raw::new(302, "text/plain", 0, b"");
    moved.head += &format!("Location: {}/Items\r\n", elsewhere.base());
    server.world().insists = Some(moved);
    let error = provider.home().await.expect_err("it has moved").to_string();
    assert!(error.contains("has moved"), "{error}");
    assert!(elsewhere.world().seen.is_empty());
}

#[tokio::test]
async fn emby_is_not_asked_for_what_it_sells() {
    let server = Server::start(Flavour::Emby).await;
    let provider = signed_in(&server).await;
    server.world().seen.clear();
    let caps = provider.capabilities();
    assert!(!caps.has(Capability::Saving) && !caps.has(Capability::Lyrics));
    let error = cannot_save(&provider).await;
    assert!(matches!(
        error,
        ProviderError::Unsupported(Capability::Saving)
    ));
    let lyrics = provider.lyrics(&id(Flavour::Emby, KELP)).await;
    assert!(matches!(
        lyrics,
        Err(ProviderError::Unsupported(Capability::Lyrics))
    ));
    assert!(server.world().seen.is_empty());
}

#[tokio::test]
async fn emby_is_found_wherever_its_api_is() {
    // Someone copies the address out of the browser, or knows of `/emby`.
    let server = Server::start(Flavour::Emby).await;
    for typed in ["", "/emby", "/emby/", "/web/index.html#!/home"] {
        let (provider, secrets) = provider(Flavour::Emby);
        let credentials = Credentials::Server {
            address: format!("{}{typed}", server.address),
            username: "robin".into(),
            password: PASSWORD.into(),
        };
        provider.sign_in(credentials).await.expect("it signs in");
        let kept = kept(Flavour::Emby, &secrets).await;
        assert!(kept.contains(&format!("{}\"", server.base())), "{typed}");
        provider.home().await.expect("it opens");
    }

    let server = Server::start(Flavour::Emby).await;
    server.world().only_at_the_root = true;
    signed_in(&server).await.home().await.expect("it opens");
}

#[tokio::test]
async fn trouble_under_emby_does_not_hide_the_server_beside_it() {
    let server = Server::start(Flavour::Emby).await;
    server.world().only_at_the_root = true;
    let mut away = Raw::new(302, "text/plain", 0, b"");
    away.head += "Location: https://elsewhere.invalid/\r\n";
    for trouble in [away, Raw::new(502, "text/plain", 0, b"")] {
        server.world().under_emby = Some(trouble);
        signed_in(&server).await.home().await.expect("it opens");
    }
    // With nothing at either, the trouble is what there is to tell.
    let (provider, _) = provider(Flavour::Emby);
    server.world().only_at_the_root = false;
    let error = provider.sign_in(server.credentials()).await;
    let error = error.expect_err("not there");
    assert!(error.to_string().contains("not ready"), "{error}");
}

#[tokio::test]
async fn each_server_is_only_taken_for_what_it_is() {
    let server = Server::start(Flavour::Jellyfin).await;
    let (emby, _) = provider(Flavour::Emby);
    let error = emby
        .sign_in(server.credentials())
        .await
        .expect_err("another server");
    assert!(error.to_string().contains("no Emby server"), "{error}");
    assert!(server.take("/Users/AuthenticateByName").is_empty());
}

#[tokio::test]
async fn the_two_keep_their_sign_ins_apart() {
    let (jellyfin, emby) = (
        Server::start(Flavour::Jellyfin).await,
        Server::start(Flavour::Emby).await,
    );
    let secrets = Arc::new(MemorySecrets::new());
    for server in [&jellyfin, &emby] {
        let provider = with(server.world().flavour, secrets.clone());
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        let signed_in = provider.sign_in(server.credentials()).await;
        signed_in.expect("it signs in");
    }
    let leaving = with(Flavour::Emby, secrets.clone());
    leaving.sign_out().await.expect("it signs out");
    let staying = with(Flavour::Jellyfin, secrets);
    assert!(matches!(staying.auth_state().await, AuthState::SignedIn(_)));
}

#[tokio::test]
async fn a_user_emby_lets_in_later_is_not_told_to_sign_in_again() {
    let server = Server::start(Flavour::Emby).await;
    let (provider, secrets) = provider(Flavour::Emby);
    let signed_in = provider.sign_in(server.credentials()).await;
    signed_in.expect("it signs in");
    server.world().out_of_hours = true;
    let error = provider.home().await.expect_err("not now");
    assert!(error.to_string().contains("time of day"), "{error:?}");
    let next = with(Flavour::Emby, secrets);
    for provider in [&provider, &next] {
        assert!(matches!(
            provider.auth_state().await,
            AuthState::SignedIn(_)
        ));
    }
    let error = provider
        .sign_in(server.credentials())
        .await
        .expect_err("nor is anyone signed in now");
    assert!(error.to_string().contains("time of day"), "{error:?}");
    server.world().out_of_hours = false;
    next.home().await.expect("it opens");
}

#[tokio::test]
async fn only_a_playlist_is_ever_written_on_emby() {
    let server = Server::start(Flavour::Emby).await;
    let provider = signed_in(&server).await;
    server.world().seen.clear();
    // Writing would go over all that is known of any of these.
    for not_mine in [ALBUM, KELP, ARTIST, FILM, THEIRS] {
        provider
            .playlist_edit(&id(Flavour::Emby, not_mine), Some("Mine"), None)
            .await
            .expect_err("refused");
    }
    let world = server.world();
    assert!(world.seen.iter().all(|seen| seen.method == "GET"));
}

#[tokio::test]
async fn a_long_playlist_is_made_whole_on_emby() {
    let server = Server::start(Flavour::Emby).await;
    let provider = signed_in(&server).await;
    server.world().tracks = 250;
    let new = NewPlaylist {
        title: "Long & winding".into(),
        tracks: (1..=250).map(|n| id(Flavour::Emby, &track_id(n))).collect(),
        ..NewPlaylist::default()
    };
    let made = provider.playlist_create(&new).await.expect("made");
    assert_eq!(made.track_count, Some(250));
    let (list, tracks) = provider.playlist(&made.id).await.expect("it opens");
    assert_eq!(list.title, "Long & winding");
    let ids: Vec<TrackId> = tracks.into_iter().map(|track| track.id).collect();
    assert_eq!(ids, new.tracks);
}

#[tokio::test]
async fn emby_not_taking_who_sees_a_playlist_is_told() {
    let server = Server::start(Flavour::Emby).await;
    let provider = signed_in(&server).await;
    let new = NewPlaylist {
        title: "New".into(),
        ..NewPlaylist::default()
    };
    // One that others may see although it was to be private is told, with
    // all of its songs on it by then.
    server.world().tracks = 250;
    let long = NewPlaylist {
        tracks: (1..=250).map(|n| id(Flavour::Emby, &track_id(n))).collect(),
        ..new.clone()
    };
    for refusal in [403, 500] {
        server.world().refuses_to_share = Some(refusal);
        let before: Vec<String> = server.world().playlists.keys().cloned().collect();
        let error = provider.playlist_create(&long).await.expect_err("told");
        assert!(error.to_string().contains("was made"), "{error}");
        let world = server.world();
        let mut made = world
            .playlists
            .iter()
            .filter(|(id, _)| !before.contains(id));
        assert_eq!(made.next().expect("it is there").1.entries.len(), 250);
        assert!(made.next().is_none());
    }
    // The other way round it is there and harms nobody.
    let public = NewPlaylist {
        privacy: PlaylistPrivacy::Public,
        ..long
    };
    let made = provider.playlist_create(&public).await.expect("made");
    assert_eq!(made.track_count, Some(250));
    // A server too old to share any has nothing to be told.
    server.world().refuses_to_share = Some(404);
    provider.playlist_create(&new).await.expect("made");
}

async fn signing_out_forgets_and_tells_the_server(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let (provider, secrets) = provider(flavour);
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider.sign_out().await.expect("it signs out");
    assert!(server.world().tokens.is_empty());
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    let text = kept(flavour, &secrets).await;
    for gone in ["t0ken", "robin", USER, "127.0.0.1"] {
        assert!(!text.contains(gone), "{gone} is still kept");
    }
    assert!(text.contains("device_id"));
    let next = with(flavour, secrets);
    assert_eq!(next.auth_state().await, AuthState::SignedOut);
}

async fn moving_to_another_server_ends_the_session_on_the_first(flavour: Flavour) {
    let (first, second) = (Server::start(flavour).await, Server::start(flavour).await);
    let provider = signed_in(&first).await;
    provider
        .sign_in(second.credentials())
        .await
        .expect("it signs in");
    assert!(first.world().tokens.is_empty());
    assert_eq!(second.world().tokens.len(), 1);
    provider.home().await.expect("it opens");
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
async fn cannot_save(provider: &JellyfinProvider) -> ProviderError {
    let folder = Scratch::new();
    let track = plain_track_of(provider.flavour, KELP);
    let saved = provider
        .save(&track, &target(folder.path()), &ResolveOptions::default())
        .await;
    assert!(within(folder.path()).is_empty(), "something was left");
    saved.expect_err("it cannot be saved")
}

/// A track with nothing to it but its id.
fn plain_track(raw: &str) -> Track {
    plain_track_of(Flavour::Jellyfin, raw)
}

fn plain_track_of(flavour: Flavour, raw: &str) -> Track {
    Track {
        id: id(flavour, raw),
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
    let flavour = Flavour::Jellyfin;
    let server = Server::start(flavour).await;
    let address = server.address.replace("127.0.0.1", "[::ffff:7f00:1]");
    let (ours, _) = provider(flavour);
    let credentials = Credentials::Server {
        address: address.clone(),
        username: "robin".into(),
        password: PASSWORD.into(),
    };
    ours.sign_in(credentials).await.expect("it signs in");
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
    let stream = stream(flavour, &ours, AudioQuality::Normal).await;
    assert!(stream.url.starts_with(&address), "it is there by that name");
    assert_eq!(stream.own_server, Some(OwnServer { direct: true }));
}

#[tokio::test]
async fn saves_the_file_the_server_has_with_its_cover() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
    // An address that comes in from outside is not one to send the key to.
    let stranger = Server::start(Flavour::Jellyfin).await;
    let mut track = plain_track(KELP);
    track.artwork.0.push(azmusic_model::Thumbnail {
        url: format!("{}/Items/{ALBUM}/Images/Primary", stranger.address),
        width: Some(600),
        height: Some(600),
    });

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
    let saved = provider
        .save(&track, &target, &options)
        .await
        .expect("it is saved");
    assert_eq!(saved.audio, folder.path().join("s1.flac"));
    assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
    let cover = saved.cover.expect("a cover");
    assert_eq!(cover, folder.path().join("s1.cover.jpg"));
    assert_eq!(std::fs::read(&cover).expect("it is there"), PICTURE);
    assert_eq!(within(folder.path()), ["s1.cover.jpg", "s1.flac"]);
    assert!(stranger.world().seen.is_empty());

    // The key is in the header of every request and the address of none.
    let seen = std::mem::take(&mut server.world().seen);
    assert_eq!(seen.len(), 3);
    for seen in &seen {
        assert_eq!(seen.key.as_deref(), Some("t0ken1"));
        assert!(!seen.target.contains("t0ken"), "{}", seen.target);
    }
    assert_eq!(seen[1].target, format!("/Items/{KELP}/Download"));
    assert_eq!(seen[2].query["fillWidth"], "600");
}

#[tokio::test]
async fn a_song_is_saved_without_the_cover_it_cannot_have() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
    for cover in [
        None,
        Some(b"<svg>not one of ours</svg>".to_vec()),
        // Longer than any that is wanted.
        Some([PICTURE, &[0; 9 * 1024 * 1024]].concat()),
    ] {
        server.world().cover = cover;
        let folder = Scratch::new();
        let track = plain_track(KELP);
        let saved = provider
            .save(&track, &target(folder.path()), &ResolveOptions::default())
            .await
            .expect("it is saved");
        assert_eq!(saved.cover, None);
        assert_eq!(within(folder.path()), ["s1.flac"]);
    }
}

#[tokio::test]
async fn a_song_that_does_not_come_whole_leaves_nothing() {
    let server = Server::start(Flavour::Jellyfin).await;
    let mut provider = signed_in(&server).await;
    provider.limits.stall = Duration::from_millis(300);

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
        let error = cannot_save(&provider).await;
        assert!(error.to_string().contains("stopped sending"), "{error}");
        assert!(error.is_transient());
    }

    // One that breaks off before the length it gave.
    let song = song();
    server.world().sends = Raw::new(200, "audio/flac", song.len(), &song[..400_000]);
    let error = cannot_save(&provider).await;
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");

    // And one with nothing in it.
    server.world().sends = Raw::new(200, "audio/flac", 0, b"");
    let error = cannot_save(&provider).await;
    assert!(error.to_string().contains("empty"), "{error}");
}

#[tokio::test]
async fn a_server_that_sends_too_much_does_not_fill_the_disk() {
    let server = Server::start(Flavour::Jellyfin).await;
    let mut provider = signed_in(&server).await;
    provider.limits.most = 300_000;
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
        let error = cannot_save(&provider).await;
        assert!(error.to_string().contains("too large"), "{error}");
    }
    // As much as is allowed is not too much.
    provider.limits.most = song.len() as u64;
    server.world().sends = Raw::song();
    let folder = Scratch::new();
    let track = plain_track(KELP);
    provider
        .save(&track, &target(folder.path()), &ResolveOptions::default())
        .await
        .expect("it is saved");
}

#[tokio::test]
async fn a_save_that_is_dropped_leaves_nothing() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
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
        saved = provider.save(&track, &target, &options) => panic!("it ended: {saved:?}"),
        () = some_is_written => {}
    }
    assert!(within(folder.path()).is_empty());
}

#[tokio::test]
async fn what_is_not_the_song_is_not_saved_as_one() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
    for (kind, body) in [
        ("text/html", &b"<html>Welcome</html>"[..]),
        ("application/json; charset=utf-8", b"{}"),
        // A page under a song's name.
        ("audio/flac", b"\r\n<!DOCTYPE html>"),
    ] {
        server.world().sends = Raw::new(200, kind, body.len(), body);
        let error = cannot_save(&provider).await.to_string();
        assert!(error.contains("other than the song"), "{kind}: {error}");
    }
    for (status, words) in [
        (404, "not found"),
        (206, "206"),
        (500, "500"),
        (503, "not ready"),
    ] {
        server.world().sends = Raw::new(status, "audio/flac", 4, b"fLaC");
        let error = cannot_save(&provider).await.to_string();
        assert!(error.contains(words), "{status}: {error}");
    }
}

#[tokio::test]
async fn an_account_that_may_not_download_is_told_so_and_stays_signed_in() {
    let server = Server::start(Flavour::Jellyfin).await;
    let provider = signed_in(&server).await;
    server.world().sends = Raw::new(403, "text/plain", 0, b"");
    server.world().seen.clear();
    let error = cannot_save(&provider).await.to_string();
    assert!(
        error.contains("does not let this account save songs"),
        "{error}"
    );
    // No other way to the file is tried.
    let seen = std::mem::take(&mut server.world().seen);
    let asked: Vec<&str> = seen.iter().map(|seen| seen.path.as_str()).collect();
    let song = format!("/Items/{KELP}");
    assert_eq!(asked, [song.clone(), format!("{song}/Download")]);
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
}

#[tokio::test]
async fn a_save_does_not_go_where_a_server_points() {
    let (server, elsewhere) = (
        Server::start(Flavour::Jellyfin).await,
        Server::start(Flavour::Jellyfin).await,
    );
    let provider = signed_in(&server).await;
    let mut sends = Raw::new(302, "audio/flac", 0, b"");
    sends.head += &format!("Location: {}/Items/{KELP}/Download\r\n", elsewhere.address);
    server.world().sends = sends;
    let error = cannot_save(&provider).await.to_string();
    assert!(error.contains("has moved"), "{error}");
    assert!(elsewhere.world().seen.is_empty());
}

#[tokio::test]
async fn only_who_is_signed_in_saves() {
    let server = Server::start(Flavour::Jellyfin).await;
    let (nobody, _) = provider(Flavour::Jellyfin);
    let error = cannot_save(&nobody).await;
    assert!(matches!(error, ProviderError::AuthRequired), "{error:?}");

    let provider = signed_in(&server).await;
    // A 401 for this one thing is no reason to sign in again.
    server.world().sends = Raw::new(401, "text/plain", 0, b"");
    let error = cannot_save(&provider).await.to_string();
    assert!(error.contains("does not let this account"), "{error}");
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));

    server.world().tokens.clear();
    let error = cannot_save(&provider).await;
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(provider.auth_state().await, AuthState::Expired);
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

/// Makes every request there is but for saving, and shows what comes.
async fn everything(provider: &JellyfinProvider) -> Vec<String> {
    /// A value, or an error with all there is to it.
    fn show<T: std::fmt::Debug>(result: Result<T>) -> String {
        match result {
            Ok(value) => format!("{value:?}"),
            Err(error) => {
                let source = std::error::Error::source(&error).map(ToString::to_string);
                format!("{error} {error:?} {source:?}")
            }
        }
    }
    let flavour = provider.flavour;
    let (kelp, mixed): (TrackId, PlaylistId) = (id(flavour, KELP), id(flavour, MIXED));
    let low = ResolveOptions {
        quality: AudioQuality::Low,
        ..ResolveOptions::default()
    };
    let new = NewPlaylist {
        title: "New".into(),
        tracks: vec![kelp.clone()],
        ..NewPlaylist::default()
    };
    vec![
        format!("{provider:?} {:?}", provider.auth_state().await),
        show(provider.home().await),
        show(provider.search(&SearchQuery::new("tide")).await),
        show(provider.track(&kelp).await),
        show(provider.album(&id(flavour, ALBUM)).await),
        show(provider.artist(&id(flavour, ARTIST)).await),
        show(provider.playlist(&mixed).await),
        show(provider.library(LibrarySection::Playlists).await),
        show(provider.playback(&kelp, &ResolveOptions::default()).await),
        show(provider.playback(&kelp, &low).await),
        show(provider.rate(&kelp, LikeStatus::Disliked).await),
        show(provider.rate(&kelp, LikeStatus::Indifferent).await),
        show(provider.radio(&kelp).await),
        show(provider.lyrics(&kelp).await),
        show(provider.report_played(&kelp).await),
        show(
            provider
                .playlist_add(&mixed, std::slice::from_ref(&kelp))
                .await,
        ),
        show(
            provider
                .playlist_remove(&mixed, std::slice::from_ref(&kelp))
                .await,
        ),
        show(provider.playlist_edit(&mixed, Some("Again"), None).await),
        show(provider.playlist_create(&new).await),
        show(provider.playlist_delete(&mixed).await),
    ]
}

async fn what_a_server_that_behaves_gives(flavour: Flavour) -> Vec<String> {
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let mut shown = everything(&provider).await;
    shown.push(format!("{:?}", provider.sign_out().await));
    shown
}

/// The errors from servers that repeat what they were asked, key and all,
/// that point elsewhere, that refuse, and that are away.
async fn what_misbehaving_servers_lead_to(flavour: Flavour) -> Vec<String> {
    let mut shown = Vec::new();
    let server = Server::start(flavour).await;
    let provider = signed_in(&server).await;
    let repeats = format!("{{\"refused\": \"{SERVERS_WORDS} t0ken1 {PASSWORD}\"}}");
    let repeats = repeats.as_bytes();
    let mut moved = Raw::new(302, "text/html", repeats.len(), repeats);
    moved.head += &format!("Location: {}/?key=t0ken1\r\n", server.address);
    let mut answers = vec![moved];
    answers.extend(
        [200, 400, 403, 404, 429, 500, 503]
            .map(|status| Raw::new(status, "application/json", repeats.len(), repeats)),
    );
    // One that breaks off.
    answers.push(Raw::new(200, "application/json", 1000, repeats));
    for answer in answers {
        server.world().insists = Some(answer);
        // The first says who is signed in, which is no error.
        shown.extend(everything(&provider).await.split_off(1));
    }
    server.world().insists = None;

    // A wrong password, a late refusal, and a key that has run out.
    let wrong = provider.sign_in(server.credentials_with("t0ken-ish")).await;
    shown.push(format!("{:?}", wrong.expect_err("refused")));
    let asking = provider.library(LibrarySection::Tracks);
    let late = sign_in_meanwhile(&server, &provider, "/Items", asking).await;
    shown.push(format!("{:?}", late.expect_err("refused")));
    server.world().tokens.clear();
    shown.extend(everything(&provider).await.split_off(1));

    // And nobody there.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", gone.local_addr().expect("an address"));
    drop(gone);
    let (away, secrets) = self::provider(flavour);
    let signed_in = away.sign_in(server.credentials()).await;
    signed_in.expect("it signs in");
    let text = kept(flavour, &secrets).await;
    assert!(text.contains("t0ken"), "the key is what is looked for");
    let text = text.replace(&server.address, &address);
    secrets.save(flavour.id(), &text).await.expect("it saves");
    let away = with(flavour, secrets);
    shown.extend(everything(&away).await.split_off(1));
    shown
}

#[tokio::test]
async fn nothing_shown_or_logged_holds_the_key() {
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

    let server = Server::start(Flavour::Jellyfin).await;
    let mut provider = signed_in(&server).await;
    provider.limits.stall = Duration::from_millis(300);
    let folder = Scratch::new();
    let (track, target) = (plain_track(KELP), target(folder.path()));
    let options = ResolveOptions::default();
    let saved = provider.save(&track, &target, &options).await;
    assert!(saved.is_ok());
    let mut shown = vec![format!("{saved:?} {provider:?}")];

    let mut fail = |error: ProviderError| {
        let source = std::error::Error::source(&error).map(ToString::to_string);
        shown.push(format!("{error} {error:?} {source:?}"));
    };
    // A server that repeats what it was asked, key and all.
    let repeats = format!("<p>refused: {SERVERS_WORDS} t0ken1</p>");
    let repeats = repeats.as_bytes();
    let mut moved = Raw::new(302, "text/html", repeats.len(), repeats);
    moved.head += &format!("Location: {}/?key=t0ken1\r\n", server.address);
    for sends in [
        Raw::new(200, "text/html", repeats.len(), repeats),
        Raw::new(403, "text/html", repeats.len(), repeats),
        Raw::new(500, "text/html", repeats.len(), repeats),
        Raw::new(200, "audio/flac", 1_000_000, b"fLaC"),
        Raw::that_hangs(),
        moved,
    ] {
        server.world().sends = sends;
        fail(cannot_save(&provider).await);
    }
    provider.limits.most = 1000;
    server.world().sends = Raw::song();
    fail(cannot_save(&provider).await);
    server.world().tokens.clear();
    fail(cannot_save(&provider).await);
    // And with nobody there.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", gone.local_addr().expect("an address"));
    drop(gone);
    let (away, secrets) = self::provider(Flavour::Jellyfin);
    away.sign_in(server.credentials()).await.expect("signed in");
    let text = kept(Flavour::Jellyfin, &secrets)
        .await
        .replace(&server.address, &address);
    assert!(text.contains("t0ken2"), "the key is what is looked for");
    secrets
        .save(Flavour::Jellyfin.id(), &text)
        .await
        .expect("it saves");
    let away = with(Flavour::Jellyfin, secrets);
    fail(cannot_save(&away).await);
    // And with an answer that comes when the user has signed in afresh.
    let provider = signed_in(&server).await;
    let asking = provider.library(LibrarySection::Tracks);
    let late = sign_in_meanwhile(&server, &provider, "/Items", asking).await;
    fail(late.expect_err("refused"));

    for flavour in [Flavour::Jellyfin, Flavour::Emby] {
        shown.extend(what_misbehaving_servers_lead_to(flavour).await);
    }

    assert!(
        shown.iter().any(|text| text.contains("save songs")),
        "the 403 is among them"
    );
    for text in &shown {
        let words = ["Authorization", "Token", "X-Emby"];
        for not_said in ["127.0.0.1", SERVERS_WORDS].into_iter().chain(words) {
            assert!(!text.contains(not_said), "{not_said} is in: {text}");
        }
    }
    let logged = String::from_utf8(log.0.lock().expect("no panic").clone()).expect("text");
    assert!(
        logged.contains("no longer accepts the sign-in"),
        "something is logged"
    );
    assert!(
        logged.contains("no longer used"),
        "the late refusal is as well"
    );
    assert!(logged.contains("Emby"), "its lines are among them");
    shown.push(logged);
    for flavour in [Flavour::Jellyfin, Flavour::Emby] {
        shown.extend(what_a_server_that_behaves_gives(flavour).await);
    }
    for text in &shown {
        assert!(!text.contains("t0ken"), "the key is in: {text}");
        assert!(!text.contains(PASSWORD), "the password is in: {text}");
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

async fn without_a_keyring_the_sign_in_lasts_until_the_program_ends(flavour: Flavour) {
    let server = Server::start(flavour).await;
    let provider = with(flavour, Arc::new(NoSecrets));
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider.home().await.expect("it opens");
    // It is signed out, and says that something may still be kept.
    provider.sign_out().await.expect_err("nothing was cleared");
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert!(server.world().tokens.is_empty());
}
