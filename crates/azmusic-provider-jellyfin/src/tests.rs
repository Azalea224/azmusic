// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for a Jellyfin server.
//!
//! The stand-in answers in the shapes of Jellyfin's published API
//! description (12.4.0). The people and the music are made up. It holds
//! the provider to the rules a real server has: a request without the
//! right header is refused, and lists come in the parts asked for.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use azmusic_model::{LyricsBody, SearchFilter};
use azmusic_provider::testkit::{check_account, check_members_only};
use azmusic_provider::{MemorySecrets, SecretError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

const USER: &str = "0000000000000000000000000000ffff";
const PASSWORD: &str = "correct horse";
const KELP: &str = "0000000000000000000000000a000001";
const ALBUM: &str = "00000000000000000000000000000b01";
const ARTIST: &str = "00000000000000000000000000000c01";
const THEIRS: &str = "00000000000000000000000000000d01";
const MIXED: &str = "00000000000000000000000000000d02";
const FILM: &str = "00000000000000000000000000000e01";

/// One request the stand-in was sent.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: HashMap<String, String>,
    target: String,
    authorization: String,
    body: Value,
}

struct List {
    name: String,
    owner: bool,
    /// The place on the playlist, and the track there.
    entries: Vec<(String, String)>,
}

/// The server's side of things.
struct World {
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
        let entry = |place: &str, track: &str| (place.to_owned(), track.to_owned());
        let world = Arc::new(Mutex::new(World {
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
                        entries: vec![entry("p1", KELP)],
                    },
                ),
                (
                    MIXED.to_owned(),
                    List {
                        name: "A mixed bag".into(),
                        owner: true,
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
            version: "12.4.0".into(),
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
        self.credentials_with(PASSWORD)
    }

    fn credentials_with(&self, password: &str) -> Credentials {
        Credentials::Server {
            address: self.address.clone(),
            username: "robin".into(),
            password: password.into(),
        }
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
    let seen = Seen {
        method,
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        target,
        authorization: headers.get("authorization").cloned().unwrap_or_default(),
        body: serde_json::from_slice(&bytes[head_end..]).unwrap_or(Value::Null),
    };
    let (status, extra, body) = {
        let mut world = world.lock().expect("no test panicked holding it");
        world.seen.push(seen.clone());
        world.answer(&seen)
    };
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

impl World {
    fn token(seen: &Seen) -> Option<String> {
        let (_, rest) = seen.authorization.split_once("Token=\"")?;
        Some(rest.split_once('"')?.0.to_owned())
    }

    fn user_data(&self, id: &str) -> Value {
        json!({
            "PlaybackPositionTicks": 0,
            "PlayCount": 0,
            "IsFavorite": self.favourites.contains(id),
            "Likes": self.thumbs.get(id),
            "Played": false,
            "Key": id,
            "ItemId": id,
        })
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

    fn answer(&mut self, seen: &Seen) -> Answer {
        let path: Vec<&str> = seen.path.trim_matches('/').split('/').collect();
        let query = |name: &str| seen.query.get(name).map(String::as_str);
        match (seen.method.as_str(), path.as_slice()) {
            ("GET", ["System", "Info", "Public"]) => {
                return ok(json!({
                    "LocalAddress": "http://192.0.2.1:8096",
                    "ServerName": "attic",
                    "Version": self.version,
                    "ProductName": "Jellyfin Server",
                    "Id": "5e4f",
                    "StartupWizardCompleted": true,
                }));
            }
            ("POST", ["Users", "AuthenticateByName"]) => {
                for part in ["MediaBrowser Client=\"azmusic\"", "Device=\"", "Version=\""] {
                    assert!(seen.authorization.contains(part), "{part} is missing");
                }
                assert!(!seen.authorization.contains("Token"));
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
        let Some(token) = Self::token(seen).filter(|token| self.tokens.contains(token)) else {
            return status(401);
        };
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
                    .filter(|id| query("filters").is_none() || self.played.contains(id))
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
            assert!(seen.body["IsPublic"].is_boolean(), "it is always said");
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

fn provider() -> (JellyfinProvider, Arc<MemorySecrets>) {
    let secrets = Arc::new(MemorySecrets::new());
    let provider = JellyfinProvider::new(secrets.clone()).expect("a provider");
    (provider, secrets)
}

async fn signed_in(server: &Server) -> JellyfinProvider {
    let (provider, _) = provider();
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider
}

fn id<T: std::str::FromStr>(raw: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    format!("jellyfin:{raw}").parse().expect("an id")
}

async fn kept(secrets: &MemorySecrets) -> String {
    secrets
        .load(PROVIDER_ID)
        .await
        .expect("it loads")
        .expect("something is kept")
}

#[tokio::test]
async fn follows_the_rules_for_a_service_with_members_only() {
    let server = Server::start().await;
    let (provider, _) = provider();
    check_members_only(&provider, server.credentials(), &id(KELP)).await;
    check_account(&provider, server.credentials(), &id(KELP)).await;
}

#[tokio::test]
async fn signing_in_keeps_the_token_and_not_the_password() {
    let server = Server::start().await;
    let (provider, secrets) = provider();
    let account = provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    assert_eq!(account.name, "robin");
    assert_eq!(
        account.avatar_url,
        Some(format!(
            "{}/UserImage?userId={USER}&tag=face",
            server.address
        ))
    );
    let text = kept(&secrets).await;
    assert!(text.contains("t0ken1"));
    assert!(!text.contains(PASSWORD));

    // The next run takes it up, and asks the server once whether it holds.
    server.world().seen.clear();
    let next = JellyfinProvider::new(secrets.clone()).expect("a provider");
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
    assert!(
        seen[0]
            .authorization
            .contains(&format!("DeviceId=\"{device}\""))
    );
}

#[tokio::test]
async fn a_wrong_password_signs_nobody_in() {
    let server = Server::start().await;
    let (provider, secrets) = provider();
    let error = provider
        .sign_in(server.credentials_with("hunter2"))
        .await
        .expect_err("refused")
        .to_string();
    assert!(error.contains("user name and password"), "{error}");
    assert!(!error.contains("hunter2"));
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(secrets.load(PROVIDER_ID).await, Ok(None));
}

#[tokio::test]
async fn the_address_is_looked_at_before_a_password_is_sent() {
    let server = Server::start().await;
    let (provider, _) = provider();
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
    server.world().version = "10.8.13".into();
    let error = provider
        .sign_in(server.credentials())
        .await
        .expect_err("too old");
    assert!(error.to_string().contains("10.9"), "{error}");
    assert!(server.take("/Users/AuthenticateByName").is_empty());

    // Something that is there and is not Jellyfin.
    let error = provider
        .sign_in(with(format!("{}/nowhere", server.address)))
        .await
        .expect_err("not a server");
    assert!(error.to_string().contains("no Jellyfin server"), "{error}");
}

#[tokio::test]
async fn no_password_goes_where_a_server_points() {
    // One that sends everybody on to a server over http, under another
    // host's name.
    let server = Server::start().await;
    let elsewhere = server.address.replace("127.0.0.1", "localhost");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut bytes = [0; 4096];
            let _ = stream.read(&mut bytes).await;
            let reply = format!(
                "HTTP/1.1 307 Moved\r\nLocation: {elsewhere}/System/Info/Public\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    let (provider, _) = provider();
    let error = provider
        .sign_in(Credentials::Server {
            address,
            username: "robin".into(),
            password: PASSWORD.into(),
        })
        .await
        .expect_err("refused");
    assert!(error.to_string().contains("not safe"), "{error}");
    assert!(server.world().seen.is_empty());
}

#[tokio::test]
async fn a_server_that_is_away_is_a_network_problem_and_not_a_sign_out() {
    let (provider, secrets) = provider();
    let server = Server::start().await;
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    // Nothing listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", gone.local_addr().expect("an address"));
    drop(gone);
    let text = kept(&secrets).await.replace(&server.address, &address);
    secrets.save(PROVIDER_ID, &text).await.expect("it saves");

    let next = JellyfinProvider::new(secrets).expect("a provider");
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    let error = next.home().await.expect_err("nothing there");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("127.0.0.1") && !shown.contains("t0ken"));
}

#[tokio::test]
async fn a_token_the_server_drops_is_an_expired_sign_in() {
    let server = Server::start().await;
    let (provider, secrets) = provider();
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
    let next = JellyfinProvider::new(secrets).expect("a provider");
    assert_eq!(next.auth_state().await, AuthState::Expired);

    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in again");
    provider.home().await.expect("it works again");
}

#[tokio::test]
async fn searches() {
    let server = Server::start().await;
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

#[tokio::test]
async fn opens_an_album_an_artist_and_a_playlist() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;

    let (album, tracks) = provider.album(&id(ALBUM)).await.expect("it opens");
    assert_eq!((album.title.as_str(), album.year), ("Low Tide", Some(2019)));
    assert_eq!(tracks.len(), 3);
    let cover = &album.artwork.best_for(500).expect("a cover").url;
    assert!(cover.starts_with(&format!("{}/Items/{ALBUM}/Images/Primary", server.address)));
    assert!(!cover.contains("t0ken"));

    let (artist, page) = provider.artist(&id(ARTIST)).await.expect("it opens");
    assert_eq!(artist.name, "The Paper Boats");
    assert_eq!(page.shelves[0].title, "Songs");

    let (theirs, _) = provider.playlist(&id(THEIRS)).await.expect("it opens");
    assert!(!theirs.editable);
    let (mine, tracks) = provider.playlist(&id(MIXED)).await.expect("it opens");
    assert!(mine.editable);
    // The film on it is not music.
    assert_eq!(tracks.len(), 3);

    // An id of the wrong kind is not found, nor is one that is no id.
    for error in [
        provider.album(&id(ARTIST)).await.err(),
        provider.album(&id("../Users/Me")).await.err(),
        provider.album(&id(&track_id(99))).await.err(),
    ] {
        assert!(matches!(error, Some(ProviderError::NotFound(_))));
    }
}

#[tokio::test]
async fn a_long_library_is_read_in_parts_and_not_without_end() {
    let server = Server::start().await;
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

#[tokio::test]
async fn a_like_is_a_favourite_and_takes_a_dislike_back() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    let kelp: TrackId = id(KELP);
    let now = async || provider.track(&kelp).await.expect("a track").like;

    provider.rate(&kelp, LikeStatus::Liked).await.expect("ok");
    assert_eq!(now().await, LikeStatus::Liked);
    let liked = provider.library(LibrarySection::Liked).await.expect("ok");
    assert_eq!(liked.len(), 1);

    provider
        .rate(&kelp, LikeStatus::Disliked)
        .await
        .expect("ok");
    assert_eq!(now().await, LikeStatus::Disliked);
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

#[tokio::test]
async fn edits_a_playlist() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    let mixed: PlaylistId = id(MIXED);

    // It is on there twice, and goes from both places.
    provider
        .playlist_remove(&mixed, &[id(KELP)])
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
    let many: Vec<TrackId> = (1..=250).map(|n| id(&track_id(n))).collect();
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
        .playlist_add(&id(THEIRS), &[id(KELP)])
        .await
        .expect_err("not theirs to change");
    assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
}

#[tokio::test]
async fn only_a_playlist_of_the_users_is_ever_deleted() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    // The server would delete the files of any of these.
    for not_mine in [ALBUM, KELP, ARTIST, FILM, THEIRS] {
        provider
            .playlist_delete(&id(not_mine))
            .await
            .expect_err("refused");
    }
    assert!(server.world().deleted.is_empty());
    provider.playlist_delete(&id(MIXED)).await.expect("deleted");
    assert_eq!(server.world().deleted, [MIXED]);
}

#[tokio::test]
async fn an_unlisted_playlist_is_made_for_its_owner_alone() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    for (privacy, public) in [
        (PlaylistPrivacy::Private, false),
        (PlaylistPrivacy::Unlisted, false),
        (PlaylistPrivacy::Public, true),
    ] {
        server.world().seen.clear();
        let new = NewPlaylist {
            title: "New".into(),
            privacy,
            ..NewPlaylist::default()
        };
        provider.playlist_create(&new).await.expect("made");
        assert_eq!(server.take("/Playlists")[0].body["IsPublic"], public);
    }
}

async fn stream(provider: &JellyfinProvider, quality: AudioQuality) -> StreamDescriptor {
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
async fn a_stream_carries_the_token_in_a_header_and_not_in_its_address() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    let file = stream(&provider, AudioQuality::Normal).await;
    assert!(
        file.url
            .starts_with(&format!("{}/Audio/{KELP}/stream?", server.address))
    );
    assert!(file.url.contains("static=true"));
    assert_eq!(file.codec.as_deref(), Some("flac"));
    assert_eq!(file.bitrate_kbps, Some(900));
    assert_eq!(file.duration, Some(std::time::Duration::from_secs(180)));

    let small = stream(&provider, AudioQuality::Low).await;
    assert!(small.url.contains(&format!("/Audio/{KELP}/universal?")));
    assert!(small.url.contains("maxStreamingBitrate=128000"));

    for stream in [file, small] {
        assert!(!stream.url.contains("t0ken"));
        assert!(stream.headers["Authorization"].contains("Token=\"t0ken1\""));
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

#[tokio::test]
async fn a_play_is_counted_and_in_the_history() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    let history = async || {
        let items = provider.library(LibrarySection::History).await;
        items.expect("it opens").len()
    };
    assert_eq!(history().await, 0);
    provider.report_played(&id(KELP)).await.expect("taken");
    assert_eq!(history().await, 1);
    let home = provider.home().await.expect("it opens");
    let titles: Vec<&str> = home.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Recently added", "Recently played"]);
}

#[tokio::test]
async fn lyrics_and_radio() {
    let server = Server::start().await;
    let provider = signed_in(&server).await;
    let lyrics = provider.lyrics(&id(KELP)).await.expect("an answer");
    let Some(LyricsBody::Synced(lines)) = lyrics.map(|lyrics| lyrics.body) else {
        panic!("the lyrics are timed");
    };
    assert_eq!(lines[1].start, std::time::Duration::from_millis(2500));
    assert_eq!(
        provider.lyrics(&id(&track_id(2))).await.expect("an answer"),
        None
    );
    let radio = provider.radio(&id(KELP)).await.expect("a mix");
    assert_eq!(radio.len(), 2);
}

#[tokio::test]
async fn signing_out_forgets_and_tells_the_server() {
    let server = Server::start().await;
    let (provider, secrets) = provider();
    provider
        .sign_in(server.credentials())
        .await
        .expect("it signs in");
    provider.sign_out().await.expect("it signs out");
    assert!(server.world().tokens.is_empty());
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    let text = kept(&secrets).await;
    for gone in ["t0ken", "robin", USER, "127.0.0.1"] {
        assert!(!text.contains(gone), "{gone} is still kept");
    }
    assert!(text.contains("device_id"));
    let next = JellyfinProvider::new(secrets).expect("a provider");
    assert_eq!(next.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn moving_to_another_server_ends_the_session_on_the_first() {
    let (first, second) = (Server::start().await, Server::start().await);
    let provider = signed_in(&first).await;
    provider
        .sign_in(second.credentials())
        .await
        .expect("it signs in");
    assert!(first.world().tokens.is_empty());
    assert_eq!(second.world().tokens.len(), 1);
    provider.home().await.expect("it opens");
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
    let provider = JellyfinProvider::new(Arc::new(NoSecrets)).expect("a provider");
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
