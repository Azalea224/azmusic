// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provider against a stand-in media server on this computer: a few
//! lines that answer a description, the three actions and some covers
//! over a made-up library, and a socket that answers searches. Both are
//! written from the same two specifications as the provider, so they
//! prove that it keeps to its own reading of them and to its rules about
//! a device that is not to be trusted; what a real server does is what
//! the test at the end is for, which is run by hand.
//!
//! Nothing here leaves this computer: every socket is on `127.0.0.1` or
//! another number of this computer's own (`127.0.0.2`), and no search goes to the multicast group.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use azmusic_model::{Item, Page, SearchFilter, SearchQuery, TrackId};
use azmusic_provider::testkit::check_members_only;
use azmusic_provider::{
    AuthState, Capability, Credentials, LibrarySection, MemorySecrets, Needed, OwnServer, Playback,
    Provider, ProviderError, ResolveOptions, SecretStore, ServerSignIn, SignInChoice, SignInMethod,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

use crate::http::{REFUSAL, Waits};
use crate::xml::{self, Limits, escaped};
use crate::{PROVIDER_ID, Seeking, UpnpProvider, known, ssdp};

/// A folder of a test's own, gone when the test is.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-upnp-{}-{made}", std::process::id());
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

const UDN: &str = "uuid:4d696e69-444c-164e-9d41-0000000000aa";
const OTHER_UDN: &str = "uuid:4d696e69-444c-164e-9d41-0000000000bb";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0 a made-up picture";

/// One thing the stand-in holds.
#[derive(Clone)]
struct Object {
    id: String,
    parent: String,
    class: String,
    title: String,
    /// What else is said of it, as it is written.
    more: String,
    /// Written in place of all the above, when a row is to be odd.
    whole: Option<String>,
}

fn object(id: &str, parent: &str, class: &str, title: &str, more: &str) -> Object {
    Object {
        id: id.into(),
        parent: parent.into(),
        class: class.into(),
        title: title.into(),
        more: more.into(),
        whole: None,
    }
}

fn folder(id: &str, parent: &str, title: &str) -> Object {
    object(id, parent, "object.container.storageFolder", title, "")
}

fn song(id: &str, parent: &str, title: &str, more: &str) -> Object {
    object(id, parent, "object.item.audioItem.musicTrack", title, more)
}

/// A `res` for a file of the kind its ending says.
fn res(address: &str) -> String {
    let kind = match address.rsplit('.').next() {
        Some("flac") => "audio/flac",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/x-wav",
        Some("mp4") => "video/mp4",
        Some("jpg") => "image/jpeg",
        _ => "audio/mpeg",
    };
    format!(
        "<res protocolInfo=\"http-get:*:{kind}:DLNA.ORG_OP=01;DLNA.ORG_CI=0\" \
         duration=\"0:03:20.500\" bitrate=\"40000\" size=\"8020000\">{}</res>",
        escaped(address)
    )
}

/// How the stand-in answers an action.
#[derive(Clone, PartialEq)]
enum How {
    AsAsked,
    /// Takes the request and says nothing.
    Silent,
    /// As asked, after so long.
    Slowly(Duration),
    /// Answers with more than is read, with or without saying how much.
    TooMuch {
        said: bool,
    },
    /// Sends the asker elsewhere.
    Elsewhere(String),
}

/// An answer at a path: a status, maybe a header, and what follows.
type Canned = (u16, Option<(String, String)>, Vec<u8>);

/// What the stand-in holds and how it behaves.
struct World {
    udn: String,
    name: String,
    /// The control address, as the description writes it.
    control: String,
    /// What the server says its search can be asked.
    caps: String,
    objects: Vec<Object>,
    /// Whether it says how many there are in all.
    totals: bool,
    /// The most rows it sends at a time.
    at_a_time: usize,
    /// Whether it looks at where a list is to begin, and at how much is
    /// asked for.
    minds_start: bool,
    minds_count: bool,
    how: How,
    /// What it answers at other paths: a status, a header, a body.
    pages: HashMap<String, Canned>,
    seen: Vec<Seen>,
}

/// One request the stand-in got.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    action: String,
    arguments: Vec<(String, String)>,
    /// The whole of it, as it came.
    raw: String,
}

impl Seen {
    fn argument(&self, name: &str) -> &str {
        self.arguments
            .iter()
            .find(|(known, _)| known == name)
            .map_or("", |(_, value)| value.as_str())
    }
}

impl World {
    /// A small library of made-up music, and a film and a photograph
    /// that are none of the provider's business.
    fn library(at: SocketAddr) -> Self {
        let here = |path: &str| format!("http://{at}{path}");
        let limpets = "<upnp:artist>The Limpets</upnp:artist><dc:creator>The Limpets</dc:creator>";
        let art = format!(
            "<upnp:albumArtURI>{}</upnp:albumArtURI>",
            here("/art/1.jpg")
        );
        let on = |album: &str| format!("<upnp:album>{album}</upnp:album>");
        let objects = vec![
            folder("1", "0", "Music"),
            folder("2", "0", "Video"),
            folder("3", "0", "Pictures"),
            song(
                "t0",
                "0",
                "A loose song at the top",
                &res(&here("/media/0.mp3")),
            ),
            object("1$al", "1", "object.container", "Albums", ""),
            object("1$ar", "1", "object.container", "Artists", ""),
            object(
                "al1",
                "1$al",
                "object.container.album.musicAlbum",
                "Tide Pools",
                &format!("{limpets}{art}<dc:date>2026-03-01</dc:date>"),
            ),
            song(
                "t1",
                "al1",
                "Kelp Forest",
                &format!(
                    "{limpets}{}{art}{}",
                    on("Tide Pools"),
                    res(&here("/media/1.mp3"))
                ),
            ),
            song(
                "t2",
                "al1",
                "Anemone",
                &format!(
                    "{limpets}{}{}{}",
                    on("Tide Pools"),
                    res(&here("/media/2.mp3")).replace("DLNA.ORG_CI=0", "DLNA.ORG_CI=1"),
                    res(&here("/media/2.flac"))
                ),
            ),
            song(
                "t3",
                "al1",
                "Barnacle Waltz",
                &format!("{limpets}{}", res("/media/3.ogg")),
            ),
            object(
                "al2",
                "1$al",
                "object.container.album.musicAlbum",
                "Salt Marsh",
                "<upnp:artist>Sandpiper and Sons</upnp:artist>",
            ),
            song(
                "t4",
                "al2",
                "Mudflat <&> \"Quotes\"",
                &format!("{}{}", on("Salt Marsh"), res(&here("/media/4.m4a"))),
            ),
            song("t5", "al2", "Cordgrass", &res(&here("/media/5.wav"))),
            object(
                "ar1",
                "1$ar",
                "object.container.person.musicArtist",
                "The Limpets",
                "",
            ),
            object(
                "ar1$al1",
                "ar1",
                "object.container.album.musicAlbum",
                "Tide Pools",
                limpets,
            ),
            song("ar1$t", "ar1", "A single", &res(&here("/media/6.mp3"))),
            object(
                "ar2",
                "1$ar",
                "object.container.person.musicArtist",
                "Sandpiper and Sons",
                "",
            ),
            object(
                "pl1",
                "1",
                "object.container.playlistContainer",
                "Low water",
                "",
            ),
            song("pl1$1", "pl1", "Kelp Forest", &res(&here("/media/1.mp3"))),
            song("pl1$2", "pl1", "Cordgrass", &res(&here("/media/5.wav"))),
            object(
                "v1",
                "2",
                "object.item.videoItem",
                "A film about a marsh",
                &res(&here("/media/9.mp4")),
            ),
            object(
                "p1",
                "3",
                "object.item.imageItem.photo",
                "A photograph of a heron",
                &res(&here("/media/9.jpg")),
            ),
        ];
        let mut pages = HashMap::new();
        pages.insert("/art/1.jpg".to_owned(), (200, None, JPEG.to_vec()));
        Self {
            udn: UDN.into(),
            name: "Attic shelf".into(),
            control: "/ctl/ContentDir".into(),
            caps: "dc:title,upnp:class,upnp:artist".into(),
            objects,
            totals: true,
            at_a_time: usize::MAX,
            minds_start: true,
            minds_count: true,
            how: How::AsAsked,
            pages,
            seen: Vec::new(),
        }
    }

    fn description(&self) -> String {
        format!(
            "<?xml version=\"1.0\"?>\
             <root xmlns=\"urn:schemas-upnp-org:device-1-0\">\
             <specVersion><major>1</major><minor>0</minor></specVersion>\
             <device><deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType>\
             <friendlyName>{}</friendlyName><manufacturer>Nobody</manufacturer>\
             <UDN>{}</UDN><serviceList>\
             <service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType>\
             <controlURL>/ctl/ConnectionMgr</controlURL></service>\
             <service><serviceType>urn:schemas-upnp-org:service:ContentDirectory:1</serviceType>\
             <serviceId>urn:upnp-org:serviceId:ContentDirectory</serviceId>\
             <controlURL>{}</controlURL><eventSubURL>/evt/ContentDir</eventSubURL>\
             <SCPDURL>/ContentDir.xml</SCPDURL></service>\
             </serviceList></device></root>",
            escaped(&self.name),
            escaped(&self.udn),
            escaped(&self.control)
        )
    }

    fn written(&self, object: &Object) -> String {
        if let Some(whole) = &object.whole {
            return whole.clone();
        }
        let tag = if object.class.starts_with("object.container") {
            "container"
        } else {
            "item"
        };
        format!(
            "<{tag} id=\"{}\" parentID=\"{}\" restricted=\"1\"><dc:title>{}</dc:title>\
             <upnp:class>{}</upnp:class>{}</{tag}>",
            escaped(&object.id),
            escaped(&object.parent),
            escaped(&object.title),
            object.class,
            object.more
        )
    }

    /// The answer to a Browse or a Search: some of `rows`.
    fn listed(&self, action: &str, rows: Vec<&Object>, seen: &Seen) -> (u16, String) {
        let start: usize = seen.argument("StartingIndex").parse().unwrap_or(0);
        let asked: usize = seen.argument("RequestedCount").parse().unwrap_or(0);
        let start = if self.minds_start { start } else { 0 };
        let asked = if self.minds_count { asked } else { 0 };
        let most = if asked == 0 { usize::MAX } else { asked }.min(self.at_a_time);
        let part: Vec<&Object> = rows.iter().skip(start).take(most).copied().collect();
        let mut list = String::from(
            "<DIDL-Lite xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" \
             xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\">",
        );
        for object in &part {
            list.push_str(&self.written(object));
        }
        list.push_str("</DIDL-Lite>");
        let total = if self.totals { rows.len() } else { 0 };
        let out = format!(
            "<Result>{}</Result><NumberReturned>{}</NumberReturned>\
             <TotalMatches>{total}</TotalMatches><UpdateID>7</UpdateID>",
            escaped(&list),
            part.len()
        );
        (200, response(action, &out))
    }

    fn act(&self, seen: &Seen) -> (u16, String) {
        match seen.action.as_str() {
            "GetSearchCapabilities" => (
                200,
                response(
                    "GetSearchCapabilities",
                    &format!("<SearchCaps>{}</SearchCaps>", escaped(&self.caps)),
                ),
            ),
            "Browse" => {
                let id = seen.argument("ObjectID");
                let root = object("0", "-1", "object.container", "root", "");
                let it = std::iter::once(&root)
                    .chain(&self.objects)
                    .find(|object| object.id == id);
                match (it, seen.argument("BrowseFlag")) {
                    (None, _) => fault(701),
                    (Some(it), "BrowseMetadata") => self.listed("Browse", vec![it], seen),
                    (Some(_), "BrowseDirectChildren") => {
                        let inside = self.objects.iter().filter(|object| object.parent == id);
                        self.listed("Browse", inside.collect(), seen)
                    }
                    (Some(_), _) => fault(402),
                }
            }
            "Search" if self.caps.is_empty() => fault(401),
            "Search" => match criteria(seen.argument("SearchCriteria")) {
                Some(clauses) => {
                    let found = self.objects.iter().filter(|object| {
                        clauses.iter().all(|(property, how, value)| {
                            match (property.as_str(), how.as_str()) {
                                ("upnp:class", "derivedfrom") => object
                                    .class
                                    .strip_prefix(value.as_str())
                                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
                                ("dc:title", "contains") => {
                                    object.title.to_lowercase().contains(&value.to_lowercase())
                                }
                                _ => false,
                            }
                        })
                    });
                    self.listed("Search", found.collect(), seen)
                }
                None => fault(708),
            },
            _ => fault(401),
        }
    }
}

/// A search read as the service template writes one: `property how
/// "value"`, joined by `and`, with a backslash before a quote or a
/// backslash inside a value. `None` for anything else, which a server
/// refuses.
fn criteria(text: &str) -> Option<Vec<(String, String, String)>> {
    let mut clauses = Vec::new();
    let mut rest = text.trim();
    loop {
        let (property, after) = rest.split_once(' ')?;
        let (how, after) = after.split_once(' ')?;
        let mut letters = after.strip_prefix('"')?.char_indices();
        let mut value = String::new();
        let end = loop {
            match letters.next()? {
                (_, '\\') => value.push(letters.next()?.1),
                (at, '"') => break at,
                (_, other) => value.push(other),
            }
        };
        clauses.push((property.to_owned(), how.to_owned(), value));
        // One for the quote the value began with, one for its last.
        rest = &after[end + 2..];
        if rest.is_empty() {
            return Some(clauses);
        }
        rest = rest.strip_prefix(" and ")?;
    }
}

fn response(action: &str, out: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action}Response xmlns:u=\"urn:schemas-upnp-org:service:ContentDirectory:1\">\
         {out}</u:{action}Response></s:Body></s:Envelope>"
    )
}

fn fault(code: u32) -> (u16, String) {
    let body = format!(
        "<?xml version=\"1.0\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault>\
         <faultcode>s:Client</faultcode><faultstring>{REFUSAL}</faultstring><detail>\
         <{REFUSAL} xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode>\
         <errorDescription>No</errorDescription></{REFUSAL}></detail></s:Fault></s:Body>\
         </s:Envelope>"
    );
    (500, body)
}

/// What a connection is answered with.
enum Reply {
    Send {
        status: u16,
        header: Option<(String, String)>,
        body: Vec<u8>,
        /// Whether the answer says how long it is.
        said: bool,
    },
    Nothing,
}

fn send(status: u16, body: impl Into<Vec<u8>>) -> Reply {
    Reply::Send {
        status,
        header: None,
        body: body.into(),
        said: true,
    }
}

/// The stand-in media server.
struct Server {
    at: SocketAddr,
    world: Arc<Mutex<World>>,
    serving: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

impl Server {
    async fn start() -> Self {
        Self::with("127.0.0.1", World::library).await
    }

    async fn with(ip: &str, world: impl FnOnce(SocketAddr) -> World) -> Self {
        let listener = TcpListener::bind((ip, 0)).await.expect("a port");
        let at = listener.local_addr().expect("an address");
        let world = Arc::new(Mutex::new(world(at)));
        let shared = world.clone();
        let serving = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        Self { at, world, serving }
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("held by no panic")
    }

    fn description(&self) -> String {
        format!("http://{}/rootDesc.xml", self.at)
    }

    fn seen(&self) -> Vec<Seen> {
        self.world().seen.clone()
    }

    /// The actions asked for, by name.
    fn actions(&self) -> Vec<String> {
        let seen = self.seen();
        let actions = seen.iter().filter(|seen| !seen.action.is_empty());
        actions.map(|seen| seen.action.clone()).collect()
    }

    fn forget(&self) {
        self.world().seen.clear();
    }
}

async fn serve(mut stream: TcpStream, world: Arc<Mutex<World>>) {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    let body_at = loop {
        match stream.read(&mut chunk).await {
            Ok(read) if read > 0 => bytes.extend_from_slice(&chunk[..read]),
            _ => return,
        }
        if let Some(at) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..body_at]).into_owned();
    let header = |name: &str| {
        head.lines().skip(1).find_map(|line| {
            let (known, value) = line.split_once(':')?;
            known
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length: usize = header("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    while bytes.len() < body_at + length {
        match stream.read(&mut chunk).await {
            Ok(read) if read > 0 => bytes.extend_from_slice(&chunk[..read]),
            _ => return,
        }
    }
    let mut first = head.lines().next().unwrap_or_default().split(' ');
    let (method, path) = (
        first.next().unwrap_or_default().to_owned(),
        first.next().unwrap_or_default().to_owned(),
    );
    let body = String::from_utf8_lossy(&bytes[body_at..]).into_owned();
    let action = header("soapaction")
        .and_then(|action| Some(action.trim_matches('"').rsplit_once('#')?.1.to_owned()))
        .unwrap_or_default();
    let roomy = Limits {
        depth: 16,
        elements: 1_000,
        text: 100_000,
    };
    let read = xml::read(&body, roomy).root;
    let call = read
        .as_ref()
        .and_then(|root| root.child("Body")?.children.first());
    let arguments = call
        .map(|call| {
            let arguments = call.children.iter();
            arguments
                .map(|argument| (argument.name.clone(), argument.text.clone()))
                .collect()
        })
        .unwrap_or_default();
    let seen = Seen {
        method,
        path,
        action,
        arguments,
        raw: String::from_utf8_lossy(&bytes).into_owned(),
    };
    let mut slowly = Duration::ZERO;
    let reply = {
        let mut world = world.lock().expect("held by no panic");
        world.seen.push(seen.clone());
        if let Some((status, header, body)) = world.pages.get(&seen.path) {
            Reply::Send {
                status: *status,
                header: header.clone(),
                body: body.clone(),
                said: true,
            }
        } else if seen.path == "/rootDesc.xml" && seen.method == "GET" {
            send(200, world.description())
        } else if seen.method == "POST" && seen.path == "/ctl/ContentDir" {
            match world.how.clone() {
                How::AsAsked => {
                    let (status, body) = world.act(&seen);
                    send(status, body)
                }
                How::Slowly(wait) => {
                    slowly = wait;
                    let (status, body) = world.act(&seen);
                    send(status, body)
                }
                How::Silent => Reply::Nothing,
                How::TooMuch { said } => Reply::Send {
                    status: 200,
                    header: None,
                    body: vec![b' '; crate::http::MOST_OF_ANSWER + 1024],
                    said,
                },
                How::Elsewhere(to) => Reply::Send {
                    status: 307,
                    header: Some(("Location".into(), to)),
                    body: Vec::new(),
                    said: true,
                },
            }
        } else {
            send(404, "nothing here")
        }
    };
    tokio::time::sleep(slowly).await;
    match reply {
        Reply::Nothing => tokio::time::sleep(Duration::from_secs(30)).await,
        Reply::Send {
            status,
            header,
            body,
            said,
        } => {
            let mut head = format!("HTTP/1.1 {status} Said\r\nConnection: close\r\n");
            if said {
                head.push_str(&format!("Content-Length: {}\r\n", body.len()));
            }
            if let Some((name, value)) = header {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
            head.push_str("Content-Type: text/xml; charset=\"utf-8\"\r\n\r\n");
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
        }
    }
}

/// What answers searches on this computer, and counts them.
struct Announcer {
    at: SocketAddr,
    heard: Arc<Mutex<Vec<String>>>,
    answering: tokio::task::JoinHandle<()>,
}

impl Drop for Announcer {
    fn drop(&mut self) {
        self.answering.abort();
    }
}

impl Announcer {
    /// Answers every search with one answer for each of `locations`,
    /// whatever was searched for.
    async fn start(locations: Vec<String>) -> Self {
        let here = |location| ("127.0.0.1", location);
        Self::speaking(locations.into_iter().map(here).collect()).await
    }

    /// The same, each answer coming from a number of this computer's.
    async fn speaking(said: Vec<(&str, String)>) -> Self {
        let mut answers = Vec::new();
        for (from, location) in said {
            let mouth = UdpSocket::bind((from, 0)).await.expect("a port");
            answers.push((mouth, location));
        }
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("a port");
        let at = socket.local_addr().expect("an address");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let noted = heard.clone();
        let answering = tokio::spawn(async move {
            let mut datagram = vec![0_u8; 4096];
            while let Ok((length, from)) = socket.recv_from(&mut datagram).await {
                let text = String::from_utf8_lossy(&datagram[..length]).into_owned();
                let target = text
                    .lines()
                    .find_map(|line| line.strip_prefix("ST:"))
                    .map(|target| target.trim().to_owned())
                    .unwrap_or_default();
                noted.lock().expect("held by no panic").push(text);
                for (mouth, location) in &answers {
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nEXT:\r\n\
                         LOCATION: {location}\r\nSERVER: Made-up/1 UPnP/1.0 Stand-in/1\r\n\
                         ST: {target}\r\nUSN: {target}\r\n\r\n"
                    );
                    let _ = mouth.send_to(answer.as_bytes(), from).await;
                }
            }
        });
        Self {
            at,
            heard,
            answering,
        }
    }

    /// How many datagrams came.
    fn heard(&self) -> usize {
        self.heard.lock().expect("held by no panic").len()
    }

    fn searches(&self) -> Vec<String> {
        self.heard.lock().expect("held by no panic").clone()
    }
}

/// A provider whose searches go to `announcer` and nowhere else.
struct Setup {
    provider: UpnpProvider,
    secrets: Arc<MemorySecrets>,
    scratch: Scratch,
}

fn seeking(announcer: SocketAddr) -> Seeking {
    Seeking {
        everyone: announcer,
        port: announcer.port(),
        window: Duration::from_millis(500),
        from: None,
    }
}

fn setup_with(announcer: SocketAddr, secrets: Arc<MemorySecrets>, waits: Waits) -> Setup {
    let scratch = Scratch::new();
    let provider = UpnpProvider::with(
        secrets.clone(),
        Some(scratch.path().to_owned()),
        waits,
        seeking(announcer),
    )
    .expect("a provider");
    Setup {
        provider,
        secrets,
        scratch,
    }
}

fn setup(announcer: SocketAddr) -> Setup {
    setup_with(announcer, Arc::new(MemorySecrets::new()), Waits::default())
}

/// A port on this computer where nothing listens.
async fn nowhere() -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").await.expect("a port");
    socket.local_addr().expect("an address")
}

fn at(address: &str) -> Credentials {
    Credentials::Server {
        address: address.into(),
        username: "robin".into(),
        password: "a-password-nobody-needs".into(),
    }
}

fn id_of(object: &str) -> String {
    known::id_of(UDN, object)
}

fn track_id(object: &str) -> TrackId {
    format!("{PROVIDER_ID}:{}", id_of(object))
        .parse()
        .expect("an id")
}

fn titles(page: &Page) -> Vec<(String, Vec<String>)> {
    page.shelves
        .iter()
        .map(|shelf| (shelf.title.clone(), shelf.items.iter().map(title).collect()))
        .collect()
}

fn title(item: &Item) -> String {
    match item {
        Item::Track(track) => track.title.clone(),
        Item::Album(album) => album.title.clone(),
        Item::Artist(artist) => artist.name.clone(),
        Item::Playlist(playlist) => playlist.title.clone(),
        Item::Category(category) => category.title.clone(),
        other => panic!("nothing of a media server's: {other:?}"),
    }
}

fn find<'a>(page: &'a Page, wanted: &str) -> &'a Item {
    page.shelves
        .iter()
        .flat_map(|shelf| &shelf.items)
        .find(|item| title(item) == wanted)
        .unwrap_or_else(|| panic!("no {wanted} on the page"))
}

fn words(error: &ProviderError) -> String {
    error.to_string()
}

/// Signs in to the stand-in by the address of its description.
async fn signed_in(server: &Server) -> Setup {
    let setup = setup(nowhere().await);
    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("the stand-in is a media server");
    setup
}

#[tokio::test]
async fn it_keeps_the_rules_of_a_source_for_members_only() {
    let server = Server::start().await;
    let setup = setup(nowhere().await);
    // "Anemone" is among what a search for "a" finds, which is how the
    // suite comes to know it before it asks for it by its id.
    check_members_only(&setup.provider, at(&server.description()), &track_id("t2")).await;
    assert_eq!(setup.secrets.load(PROVIDER_ID).await, Ok(None));
}

#[tokio::test]
async fn nothing_is_sent_until_something_is_asked_of_a_server() {
    let server = Server::start().await;
    let announcer = Announcer::start(vec![server.description()]).await;

    // With nothing kept.
    let fresh = setup(announcer.at);
    let _ = (
        fresh.provider.id(),
        fresh.provider.display_name(),
        fresh.provider.capabilities(),
        fresh.provider.sign_in_methods(),
        fresh.provider.requirements().await,
        fresh.provider.notice(),
        // What the window draws its sign-in, its library and its rows
        // from is said without a look.
        fresh.provider.server_sign_in(),
        fresh.provider.library_sections(),
        fresh.provider.categories_name(),
    );
    assert_eq!(fresh.provider.auth_state().await, AuthState::SignedOut);
    for nothing in [
        fresh.provider.home().await.map(|_| ()),
        fresh.provider.moods().await.map(|_| ()),
        fresh
            .provider
            .search(&SearchQuery::new("a"))
            .await
            .map(|_| ()),
        fresh
            .provider
            .library(LibrarySection::Albums)
            .await
            .map(|_| ()),
        fresh.provider.track(&track_id("t1")).await.map(|_| ()),
    ] {
        assert!(
            matches!(nothing, Err(ProviderError::AuthRequired)),
            "{nothing:?}"
        );
    }

    // With a server kept from an earlier run: it is named, and still
    // nothing is asked.
    let secrets = Arc::new(MemorySecrets::new());
    let kept = format!(
        "{{\"udn\":\"{UDN}\",\"name\":\"Attic shelf\",\"location\":\"{}\"}}",
        server.description()
    );
    secrets.save(PROVIDER_ID, &kept).await.expect("kept");
    let again = setup_with(announcer.at, secrets, Waits::default());
    let AuthState::SignedIn(account) = again.provider.auth_state().await else {
        panic!("a kept server is the chosen one");
    };
    assert_eq!(account.name, "Attic shelf");
    let _ = (
        again.provider.capabilities(),
        again.provider.sign_in_methods(),
    );

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(announcer.heard(), 0, "a search went out unasked");
    assert!(server.seen().is_empty(), "the server was asked unasked");
}

#[tokio::test]
async fn a_kept_server_that_is_where_it_was_costs_no_search() {
    let server = Server::start().await;
    let announcer = Announcer::start(vec![server.description()]).await;
    let first = setup(announcer.at);
    first
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    assert_eq!(
        announcer.heard(),
        0,
        "a description's address needs no search"
    );

    let again = setup_with(announcer.at, first.secrets.clone(), Waits::default());
    let home = again
        .provider
        .home()
        .await
        .expect("the kept server answers");
    assert_eq!(
        titles(&home),
        [
            (
                "On this server".to_owned(),
                vec!["Music".to_owned(), "Video".into(), "Pictures".into()]
            ),
            (
                "Songs".to_owned(),
                vec!["A loose song at the top".to_owned()]
            ),
        ]
    );
    assert_eq!(announcer.heard(), 0);
}

#[tokio::test]
async fn a_kept_server_at_another_port_is_found_by_one_search_for_its_id() {
    let server = Server::start().await;
    let announcer = Announcer::start(vec![server.description()]).await;
    let secrets = Arc::new(MemorySecrets::new());
    // Kept at a port of the same computer where nothing is any more.
    let kept = format!(
        "{{\"udn\":\"{UDN}\",\"name\":\"Attic shelf\",\"location\":\"http://{}/rootDesc.xml\"}}",
        nowhere().await
    );
    secrets.save(PROVIDER_ID, &kept).await.expect("kept");
    let setup = setup_with(announcer.at, secrets, Waits::default());
    setup.provider.home().await.expect("it is found again");

    let searches = announcer.searches();
    assert_eq!(
        searches.len(),
        ssdp::SENDS,
        "one search is that many datagrams"
    );
    assert!(
        searches[0].contains(&format!("ST: {UDN}\r\n")),
        "{}",
        searches[0]
    );
    // Where it is now is what is kept.
    let kept = setup.secrets.load(PROVIDER_ID).await.expect("read");
    assert!(kept.expect("kept").contains(&server.description()));
    // And nothing more is searched for while it answers.
    setup.provider.moods().await.expect("it answers");
    assert_eq!(announcer.heard(), ssdp::SENDS);
}

/// What an earlier run would have kept of a server described at
/// `location`.
async fn kept_at(location: &str) -> Arc<MemorySecrets> {
    let secrets = Arc::new(MemorySecrets::new());
    let kept =
        format!("{{\"udn\":\"{UDN}\",\"name\":\"Attic shelf\",\"location\":\"{location}\"}}");
    secrets.save(PROVIDER_ID, &kept).await.expect("kept");
    secrets
}

#[tokio::test]
async fn whoever_answers_for_the_chosen_server_elsewhere_is_not_taken_for_it() {
    // It has the id, the description and the library, at another number.
    let other = Server::with("127.0.0.2", World::library).await;
    let announcer = Announcer::speaking(vec![("127.0.0.2", other.description())]).await;
    let secrets = kept_at(&format!("http://{}/rootDesc.xml", nowhere().await)).await;
    let before = secrets.load(PROVIDER_ID).await;
    let setup = setup_with(announcer.at, secrets, Waits::default());
    let provider = &setup.provider;

    // Whoever asked is told in words, and what to do about it.
    let first = provider.home().await.expect_err("it is not taken");
    assert!(matches!(first, ProviderError::Other(_)), "{first:?}");
    for said in ["Attic shelf", "not found where it was", "choose it again"] {
        assert!(words(&first).contains(said), "{first}");
    }
    assert!(!words(&first).contains("127.0.0"), "{first}");
    assert_eq!(announcer.heard(), ssdp::SENDS);

    // From then on the window has a sign-in to offer again: the core
    // takes that from this error, and from this state.
    let next = provider.moods().await.expect_err("it is not taken");
    assert_eq!(next, ProviderError::AuthExpired);
    assert_eq!(provider.auth_state().await, AuthState::Expired);
    // Of a queued song the words are said each time.
    for _ in 0..2 {
        let song = provider
            .playback(&track_id("t1"), &ResolveOptions::default())
            .await
            .expect_err("nothing plays from it");
        assert_eq!(song, first);
    }

    // Nothing at all was asked of it, nothing more was searched for, and
    // what is kept is as it was.
    assert!(other.seen().is_empty(), "{:?}", other.seen());
    assert_eq!(announcer.heard(), ssdp::SENDS);
    assert_eq!(setup.secrets.load(PROVIDER_ID).await, before);

    // The user may say that it is the one.
    let found = provider.sign_in_choices().await.expect("a look");
    assert_eq!(found.len(), 1);
    provider
        .sign_in(Credentials::Choice(found[0].id.clone()))
        .await
        .expect("it was found");
    provider.home().await.expect("the chosen one answers");
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
    let kept = setup.secrets.load(PROVIDER_ID).await.expect("read");
    assert!(kept.expect("kept").contains(&other.description()));
}

#[tokio::test]
async fn a_server_that_was_only_away_for_a_moment_is_found_where_it_was_again() {
    // The chosen one does not answer for a moment, and meanwhile
    // something else answers to its id.
    let server = Server::start().await;
    let other = Server::with("127.0.0.2", World::library).await;
    let announcer = Announcer::speaking(vec![("127.0.0.2", other.description())]).await;
    let waits = Waits {
        hold_off: Duration::ZERO,
        ..Waits::default()
    };
    let setup = setup_with(announcer.at, kept_at(&server.description()).await, waits);
    let provider = &setup.provider;
    let before = setup.secrets.load(PROVIDER_ID).await;
    let busy = (503, None, b"busy".to_vec());
    server.world().pages.insert("/rootDesc.xml".into(), busy);

    let first = provider.home().await.expect_err("it is not taken");
    assert!(words(&first).contains("choose it again"), "{first}");
    assert_eq!(provider.auth_state().await, AuthState::Expired);
    // Still away: the sign-in is over, and nothing is asked of the other.
    let next = provider.home().await.expect_err("still away");
    assert_eq!(next, ProviderError::AuthExpired);
    assert!(other.seen().is_empty(), "{:?}", other.seen());

    // Back where it was, it is the chosen one again without being
    // chosen, and what is kept never changed.
    server.world().pages.remove("/rootDesc.xml");
    provider.home().await.expect("it answers again");
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
    assert!(other.seen().is_empty(), "{:?}", other.seen());
    assert_eq!(setup.secrets.load(PROVIDER_ID).await, before);
}

#[tokio::test]
async fn a_server_lost_while_azmusic_runs_is_not_replaced_by_another_either() {
    let server = Server::start().await;
    let other = Server::with("127.0.0.2", World::library).await;
    let announcer = Announcer::speaking(vec![("127.0.0.2", other.description())]).await;
    let setup = setup(announcer.at);
    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    drop(server);
    tokio::task::yield_now().await;
    let gone = setup.provider.home().await.expect_err("it is gone");
    assert!(matches!(gone, ProviderError::Network(_)), "{gone:?}");
    let next = setup.provider.home().await.expect_err("it is not taken");
    assert!(words(&next).contains("choose it again"), "{next}");
    assert!(other.seen().is_empty(), "{:?}", other.seen());
    // Forgetting the choice is still a way out.
    setup.provider.sign_out().await.expect("forgotten");
    assert_eq!(setup.provider.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn the_chosen_server_is_found_though_another_answers_to_its_id_first() {
    let server = Server::start().await;
    let other = Server::with("127.0.0.2", World::library).await;
    let announcer = Announcer::speaking(vec![
        ("127.0.0.2", other.description()),
        ("127.0.0.1", server.description()),
    ])
    .await;
    let secrets = kept_at(&format!("http://{}/rootDesc.xml", nowhere().await)).await;
    let setup = setup_with(announcer.at, secrets, Waits::default());
    setup.provider.home().await.expect("it is found again");
    assert!(other.seen().is_empty(), "{:?}", other.seen());
    assert!(!server.actions().is_empty());
}

#[tokio::test]
async fn a_kept_server_that_is_gone_is_searched_for_once_and_then_left() {
    let announcer = Announcer::start(Vec::new()).await;
    let secrets = Arc::new(MemorySecrets::new());
    let kept = format!(
        "{{\"udn\":\"{UDN}\",\"name\":\"Attic shelf\",\"location\":\"http://{}/rootDesc.xml\"}}",
        nowhere().await
    );
    secrets.save(PROVIDER_ID, &kept).await.expect("kept");
    let setup = setup_with(announcer.at, secrets, Waits::default());
    for _ in 0..3 {
        let gone = setup.provider.home().await.expect_err("nothing is there");
        assert!(matches!(gone, ProviderError::Network(_)), "{gone:?}");
        assert!(words(&gone).contains("Attic shelf"), "{gone}");
    }
    // A page asks several things at once; they share the one search.
    let query = SearchQuery::new("a");
    let (a, b) = tokio::join!(setup.provider.moods(), setup.provider.search(&query));
    assert!(a.is_err() && b.is_err());
    assert_eq!(announcer.heard(), ssdp::SENDS);
    // It is still the chosen one: the user has not said otherwise.
    assert!(matches!(
        setup.provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
}

#[tokio::test]
async fn a_server_that_stops_answering_is_looked_for_afresh() {
    let server = Server::start().await;
    let announcer = Announcer::start(Vec::new()).await;
    let setup = setup(announcer.at);
    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    setup.provider.home().await.expect("it answers");
    drop(server);
    tokio::task::yield_now().await;
    let first = setup.provider.home().await.expect_err("it is gone");
    assert!(matches!(first, ProviderError::Network(_)), "{first:?}");
    assert_eq!(announcer.heard(), 0, "the first failure is only a failure");
    let second = setup.provider.home().await.expect_err("it is gone");
    assert!(matches!(second, ProviderError::Network(_)), "{second:?}");
    assert_eq!(announcer.heard(), ssdp::SENDS);
}

#[tokio::test]
async fn looking_lists_the_servers_and_choosing_takes_one() {
    let attic = Server::start().await;
    let cellar = Server::start().await;
    {
        let mut world = cellar.world();
        world.udn = OTHER_UDN.into();
        world.name = "Cellar\u{202E} box\n<b>".into();
    }
    // A device that is no media server answers too, and one is named twice.
    let other = Server::with("127.0.0.2", World::library).await;
    other.world().pages.insert(
        "/rootDesc.xml".into(),
        (
            200,
            None,
            b"<root><device><deviceType>urn:x:device:Light:1</deviceType></device></root>".to_vec(),
        ),
    );
    let announcer = Announcer::speaking(vec![
        ("127.0.0.1", attic.description()),
        ("127.0.0.2", other.description()),
        ("127.0.0.1", cellar.description()),
        ("127.0.0.1", attic.description()),
    ])
    .await;
    let setup = setup(announcer.at);

    let found = setup.provider.discover().await.expect("a look");
    assert_eq!(announcer.heard(), ssdp::SENDS);
    assert!(announcer.searches()[0].contains("ST: urn:schemas-upnp-org:device:MediaServer:1\r\n"));
    let names: Vec<_> = found.iter().map(|found| found.name.as_str()).collect();
    assert_eq!(names, ["Attic shelf", "Cellar box <b>"]);
    assert_eq!(found[0].udn, UDN);
    assert_eq!(found[0].address, attic.description());
    // Looking chooses nothing.
    assert_eq!(setup.provider.auth_state().await, AuthState::SignedOut);

    // An id that was not found is refused, and nothing is asked for it.
    let (attic_seen, heard) = (attic.seen().len(), announcer.heard());
    let stranger = setup.provider.choose("uuid:nobody").await;
    assert!(
        matches!(stranger, Err(ProviderError::Other(_))),
        "{stranger:?}"
    );
    assert_eq!((attic.seen().len(), announcer.heard()), (attic_seen, heard));

    let account = setup
        .provider
        .choose(OTHER_UDN)
        .await
        .expect("it was found");
    assert_eq!(account.name, "Cellar box <b>");
    assert_eq!(
        setup.provider.auth_state().await,
        AuthState::SignedIn(account)
    );
    assert_eq!(announcer.heard(), heard, "choosing is no search");
    setup.provider.home().await.expect("the chosen one answers");
    assert!(!cellar.actions().is_empty());
    assert!(attic.actions().is_empty());

    // Forgetting one forgets what was found with it.
    setup.provider.sign_out().await.expect("forgotten");
    assert!(setup.provider.choose(UDN).await.is_err());
}

#[tokio::test]
async fn the_window_picks_among_what_one_look_found() {
    let attic = Server::start().await;
    let cellar = Server::start().await;
    {
        let mut world = cellar.world();
        world.udn = OTHER_UDN.into();
        world.name = "Cellar\u{202E} box\n<b>".into();
    }
    let announcer = Announcer::start(vec![attic.description(), cellar.description()]).await;
    let setup = setup(announcer.at);
    let provider: &dyn Provider = &setup.provider;

    // Picking is offered first, and the address is all that is typed.
    assert_eq!(
        provider.sign_in_methods(),
        [SignInMethod::Pick, SignInMethod::Server]
    );
    assert_eq!(
        provider.server_sign_in(),
        ServerSignIn {
            user: Needed::Unused,
            password: Needed::Unused,
            password_kept: false,
        }
    );
    assert_eq!(announcer.heard(), 0, "saying so searches nothing");

    // One look is one search, and what it found is plain and short.
    let found = provider.sign_in_choices().await.expect("a look");
    assert_eq!(announcer.heard(), ssdp::SENDS);
    assert_eq!(
        found,
        [
            SignInChoice {
                id: UDN.into(),
                name: "Attic shelf".into(),
                detail: attic.description(),
            },
            SignInChoice {
                id: OTHER_UDN.into(),
                name: "Cellar box <b>".into(),
                detail: cellar.description(),
            },
        ]
    );
    for choice in &found {
        for words in [&choice.id, &choice.name, &choice.detail] {
            assert!(words.chars().count() <= SignInChoice::LONGEST, "{words}");
            assert!(!words.contains(char::is_control), "{words:?}");
        }
    }
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);

    // One that was not found is refused, and nothing is asked for it.
    let (seen, heard) = (cellar.seen().len(), announcer.heard());
    let stranger = provider
        .sign_in(Credentials::Choice("uuid:nobody".into()))
        .await;
    assert!(
        matches!(stranger, Err(ProviderError::Other(_))),
        "{stranger:?}"
    );
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);

    // The one picked is the chosen one, with no further look.
    let account = provider
        .sign_in(Credentials::Choice(OTHER_UDN.into()))
        .await
        .expect("it was found");
    assert_eq!(account.name, "Cellar box <b>");
    assert_eq!((cellar.seen().len(), announcer.heard()), (seen, heard));
    assert_eq!(provider.auth_state().await, AuthState::SignedIn(account));
    provider.home().await.expect("the chosen one answers");
    assert!(!cellar.actions().is_empty());
    assert!(attic.actions().is_empty());

    // Another way of signing in is refused in words.
    let cookies = provider
        .sign_in(Credentials::CookieHeader("a=b".into()))
        .await
        .expect_err("a media server takes no cookies");
    assert!(words(&cookies).contains("picked from the ones found"));
}

#[tokio::test]
async fn it_says_which_parts_its_library_has_and_that_its_categories_are_folders() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let listed = setup.provider.library_sections();
    assert_eq!(
        listed,
        [
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Playlists,
            LibrarySection::Tracks,
        ]
    );
    // Each part it lists opens, and each it leaves out is one it says
    // it does not have.
    for section in LibrarySection::ALL {
        let opened = setup.provider.library(section).await;
        assert_eq!(
            opened.is_ok(),
            listed.contains(&section),
            "{section:?}: {opened:?}"
        );
    }
    assert_eq!(setup.provider.categories_name().as_deref(), Some("Folders"));
    // A folder is what its home lists as a category.
    let home = setup.provider.home().await.expect("it answers");
    assert!(
        home.shelves
            .iter()
            .flat_map(|shelf| &shelf.items)
            .any(|item| matches!(item, Item::Category(_))),
        "{home:?}"
    );
}

#[tokio::test]
async fn signing_in_with_nothing_typed_takes_the_only_server_found() {
    let attic = Server::start().await;
    let cellar = Server::start().await;
    cellar.world().udn = OTHER_UDN.into();
    cellar.world().name = "Cellar box".into();

    let one = Announcer::start(vec![attic.description()]).await;
    let setup_one = setup(one.at);
    let account = setup_one
        .provider
        .sign_in(at("*"))
        .await
        .expect("one answers");
    assert_eq!(account.name, "Attic shelf");
    assert_eq!(one.heard(), ssdp::SENDS);
    // The same with nothing at all, which the window cannot send today.
    setup_one
        .provider
        .sign_in(at("  "))
        .await
        .expect("one answers");

    // Several: none is taken, and the list of what was found is where
    // to pick one. The error names no server and no address.
    let two = Announcer::start(vec![attic.description(), cellar.description()]).await;
    let setup_two = setup(two.at);
    let several = setup_two
        .provider
        .sign_in(at("*"))
        .await
        .expect_err("two answer");
    assert!(
        words(&several).starts_with("More than one media server answered. Look for servers"),
        "{several}"
    );
    for part in ["Attic shelf", "Cellar box", "127.0.0.1", "http"] {
        assert!(!words(&several).contains(part), "{several}");
    }
    assert_eq!(setup_two.provider.auth_state().await, AuthState::SignedOut);

    // None.
    let none = Announcer::start(Vec::new()).await;
    let setup_none = setup(none.at);
    let nobody = setup_none
        .provider
        .sign_in(at("*"))
        .await
        .expect_err("nobody answers");
    assert!(
        words(&nobody).contains("No media server answered"),
        "{nobody}"
    );
    assert_eq!(none.heard(), ssdp::SENDS);
}

#[tokio::test]
async fn a_computers_address_searches_that_computer_alone() {
    let server = Server::start().await;
    let announcer = Announcer::start(vec![server.description()]).await;
    let setup = setup(announcer.at);
    // The port typed is the server's own, not the one searches go to.
    for typed in ["127.0.0.1", &server.at.to_string()] {
        let account = setup.provider.sign_in(at(typed)).await.expect("it answers");
        assert_eq!(account.name, "Attic shelf");
    }
    // Each search goes to everyone and to the computer that was typed,
    // which in this test are the same socket.
    let searches = announcer.searches();
    assert_eq!(searches.len(), 2 * 2 * ssdp::SENDS);
    assert!(
        searches[0].starts_with("M-SEARCH * HTTP/1.1\r\n"),
        "{}",
        searches[0]
    );
    assert!(searches[0].contains(&format!("HOST: {}\r\n", announcer.at)));

    // An address out on the internet is refused before anything is sent.
    let heard = announcer.heard();
    for far in [
        "8.8.8.8",
        "http://203.0.113.7:8200/rootDesc.xml",
        "https://nas.example/desc.xml",
    ] {
        let refused = setup.provider.sign_in(at(far)).await.expect_err("far away");
        assert!(matches!(refused, ProviderError::Other(_)), "{refused:?}");
    }
    assert_eq!(announcer.heard(), heard);
}

#[tokio::test]
async fn a_name_is_looked_up_once_and_its_number_used_from_then_on() {
    let server = Server::start().await;
    let setup = setup(nowhere().await);
    // This computer's own name is the one name that needs no network.
    let named = format!("http://localhost:{}/rootDesc.xml", server.at.port());
    setup
        .provider
        .sign_in(at(&named))
        .await
        .expect("the name leads here");
    let kept = setup.secrets.load(PROVIDER_ID).await.expect("read");
    let kept = kept.expect("kept");
    assert!(
        kept.contains(&server.description()) && !kept.contains("localhost"),
        "{kept}"
    );
    setup
        .provider
        .search(&SearchQuery::new("kelp"))
        .await
        .expect("a search");
    let played = setup
        .provider
        .playback(&track_id("t1"), &ResolveOptions::default())
        .await
        .expect("it plays");
    let Playback::Stream(stream) = played else {
        panic!("a stream");
    };
    assert_eq!(stream.url, format!("http://{}/media/1.mp3", server.at));
    // Every request named the number, as the Host header shows.
    for seen in server.seen() {
        assert!(
            seen.raw
                .to_lowercase()
                .contains(&format!("host: {}", server.at)),
            "{}",
            seen.raw
        );
    }
}

#[tokio::test]
async fn only_an_address_chooses_and_what_comes_with_it_goes_nowhere() {
    let server = Server::start().await;
    let setup = setup(nowhere().await);
    for other in [
        Credentials::Browser("firefox".into()),
        Credentials::CookieHeader("a=b".into()),
        Credentials::Token("a-token".into()),
        Credentials::Address("https://music.example/?code=1".into()),
    ] {
        let refused = setup.provider.sign_in(other).await;
        assert!(
            matches!(refused, Err(ProviderError::Other(_))),
            "{refused:?}"
        );
    }
    assert!(server.seen().is_empty());

    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    setup.provider.home().await.expect("home");
    setup
        .provider
        .search(&SearchQuery::new("a"))
        .await
        .expect("search");
    let kept = setup
        .secrets
        .load(PROVIDER_ID)
        .await
        .expect("read")
        .expect("kept");
    let asked: String = server.seen().iter().map(|seen| seen.raw.clone()).collect();
    for secret in ["robin", "a-password-nobody-needs"] {
        assert!(
            !kept.contains(secret) && !asked.contains(secret),
            "{secret} went somewhere"
        );
    }
    // What is kept is the server's id, its name and where it was.
    let kept: serde_json::Value = serde_json::from_str(&kept).expect("JSON");
    assert_eq!(
        kept,
        serde_json::json!({"udn": UDN, "name": "Attic shelf", "location": server.description()})
    );
    // No header that could carry anything of the user's.
    assert!(!asked.to_lowercase().contains("authorization:"));
    assert!(!asked.to_lowercase().contains("cookie:"));
}

#[tokio::test]
async fn the_choice_lasts_until_it_is_taken_back() {
    let server = Server::start().await;
    let first = signed_in(&server).await;
    let again = setup_with(nowhere().await, first.secrets.clone(), Waits::default());
    let AuthState::SignedIn(account) = again.provider.auth_state().await else {
        panic!("kept from the run before");
    };
    assert_eq!(account.name, "Attic shelf");
    again.provider.sign_out().await.expect("forgotten");
    assert_eq!(again.provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(again.secrets.load(PROVIDER_ID).await, Ok(None));
    let nobody = again.provider.home().await;
    assert!(
        matches!(nobody, Err(ProviderError::AuthRequired)),
        "{nobody:?}"
    );

    // What is kept is not believed either: rubbish is nobody, and a name
    // is made fit to show again.
    for (kept, name) in [
        ("not JSON".to_owned(), None),
        (
            "{\"udn\":\"../../x\",\"name\":\"n\",\"location\":\"http://127.0.0.1/\"}".to_owned(),
            None,
        ),
        (
            format!(
                "{{\"udn\":\"{UDN}\",\"name\":\"A\\u001b[31m\\nshelf\",\"location\":\"file:///etc/passwd\"}}"
            ),
            Some("A [31m shelf"),
        ),
    ] {
        let secrets = Arc::new(MemorySecrets::new());
        secrets.save(PROVIDER_ID, &kept).await.expect("kept");
        let setup = setup_with(nowhere().await, secrets, Waits::default());
        match (setup.provider.auth_state().await, name) {
            (AuthState::SignedOut, None) => {}
            (AuthState::SignedIn(account), Some(name)) => assert_eq!(account.name, name),
            other => panic!("{kept}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn folders_open_down_to_the_songs() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;

    let folders = provider.moods().await.expect("the top folders");
    assert_eq!(folders.title, "Folders");
    assert_eq!(
        titles(&folders),
        [(
            "On this server".to_owned(),
            vec!["Music".to_owned(), "Video".into(), "Pictures".into()]
        )]
    );
    let Item::Category(music) = find(&folders, "Music") else {
        panic!("a folder is a category");
    };
    assert_eq!(music.id.to_string(), format!("upnp:{}", id_of("1")));
    let music = provider.category(&music.id).await.expect("it opens");
    assert_eq!(music.title, "Music");
    assert_eq!(
        titles(&music),
        [(
            "Folders".to_owned(),
            vec!["Albums".to_owned(), "Artists".into(), "Low water".into()]
        )]
    );
    assert!(matches!(find(&music, "Low water"), Item::Playlist(_)));
    let Item::Category(albums) = find(&music, "Albums") else {
        panic!("a plain container is a folder");
    };
    let albums = provider.category(&albums.id).await.expect("it opens");
    let Item::Album(tide) = find(&albums, "Tide Pools") else {
        panic!("an album is an album");
    };
    assert_eq!(tide.year, Some(2026));
    assert_eq!(tide.artists[0].name, "The Limpets");

    let (album, tracks) = provider.album(&tide.id).await.expect("it opens");
    assert_eq!(album.id, tide.id);
    let names: Vec<_> = tracks.iter().map(|track| track.title.as_str()).collect();
    assert_eq!(names, ["Kelp Forest", "Anemone", "Barnacle Waltz"]);
    let kelp = &tracks[0];
    assert_eq!(kelp.id, track_id("t1"));
    assert_eq!(kelp.duration, Some(Duration::from_millis(200_500)));
    assert_eq!(kelp.artists[0].name, "The Limpets");
    let on = kelp.album.as_ref().expect("on its album");
    assert_eq!(
        (on.title.as_str(), on.id.as_ref()),
        ("Tide Pools", Some(&album.id))
    );
    // A song that does not say which album it is on is on the one it
    // lies in.
    assert_eq!(
        tracks[2].album.as_ref().map(|on| on.title.as_str()),
        Some("Tide Pools")
    );

    // An album opens as a folder too, a song as neither.
    let as_folder = format!("upnp:{}", id_of("al1")).parse().expect("an id");
    assert_eq!(
        provider.category(&as_folder).await.expect("it opens").title,
        "Tide Pools"
    );
    let song_as_folder = format!("upnp:{}", id_of("t1")).parse().expect("an id");
    let refused = provider.category(&song_as_folder).await;
    assert!(
        matches!(refused, Err(ProviderError::NotFound(_))),
        "{refused:?}"
    );
    let folder_as_album = format!("upnp:{}", id_of("1")).parse().expect("an id");
    let refused = provider.album(&folder_as_album).await;
    assert!(
        matches!(refused, Err(ProviderError::NotFound(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn artists_and_playlists_open_as_what_they_are() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let artists = provider
        .library(LibrarySection::Artists)
        .await
        .expect("artists");
    let names: Vec<_> = artists.iter().map(title).collect();
    assert_eq!(names, ["The Limpets", "Sandpiper and Sons"]);
    let Item::Artist(limpets) = &artists[0] else {
        panic!("an artist");
    };
    let (artist, page) = provider.artist(&limpets.id).await.expect("it opens");
    assert_eq!(artist.name, "The Limpets");
    assert_eq!(
        titles(&page),
        [
            ("Albums".to_owned(), vec!["Tide Pools".to_owned()]),
            ("Songs".to_owned(), vec!["A single".to_owned()]),
        ]
    );

    let playlists = provider
        .library(LibrarySection::Playlists)
        .await
        .expect("playlists");
    let Some(Item::Playlist(low)) = playlists.first() else {
        panic!("a playlist");
    };
    assert!(!low.editable, "it is the server's");
    let (playlist, tracks) = provider.playlist(&low.id).await.expect("it opens");
    assert_eq!(playlist.title, "Low water");
    let names: Vec<_> = tracks.iter().map(|track| track.title.as_str()).collect();
    assert_eq!(names, ["Kelp Forest", "Cordgrass"]);

    let albums = provider
        .library(LibrarySection::Albums)
        .await
        .expect("albums");
    let names: Vec<_> = albums.iter().map(title).collect();
    assert_eq!(names, ["Tide Pools", "Salt Marsh", "Tide Pools"]);
    let songs = provider
        .library(LibrarySection::Tracks)
        .await
        .expect("songs");
    assert_eq!(songs.len(), 9);
    assert!(songs.iter().all(|song| matches!(song, Item::Track(_))));

    for (section, capability) in [
        (LibrarySection::Liked, Capability::Rating),
        (LibrarySection::History, Capability::History),
        (LibrarySection::Podcasts, Capability::Podcasts),
        (LibrarySection::Uploads, Capability::Uploads),
    ] {
        let none = provider.library(section).await;
        assert!(
            matches!(none, Err(ProviderError::Unsupported(what)) if what == capability),
            "{none:?}"
        );
    }
}

#[tokio::test]
async fn only_sound_is_listed() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let folders = provider.moods().await.expect("folders");
    for (name, object) in [("Video", "v1"), ("Pictures", "p1")] {
        let Item::Category(folder) = find(&folders, name) else {
            panic!("a folder");
        };
        let page = provider.category(&folder.id).await.expect("it opens");
        assert!(page.shelves.is_empty(), "{name}: {page:?}");
        // And what was not listed has no id here.
        let played = provider
            .playback(&track_id(object), &ResolveOptions::default())
            .await;
        assert!(
            matches!(played, Err(ProviderError::NotFound(_))),
            "{played:?}"
        );
    }
    // A search that the server answers with a film in it shows no film.
    server.world().caps = "dc:title".into();
    let again = signed_in(&server).await;
    let found = again
        .provider
        .search(&SearchQuery::new("a"))
        .await
        .expect("a search");
    let all: Vec<String> = found
        .shelves
        .iter()
        .flat_map(|shelf| &shelf.items)
        .map(title)
        .collect();
    assert!(all.contains(&"Anemone".to_owned()), "{all:?}");
    assert!(
        !all.iter()
            .any(|title| title.contains("film") || title.contains("heron")),
        "{all:?}"
    );
}

#[tokio::test]
async fn a_track_plays_from_the_servers_own_address() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    provider
        .search(&SearchQuery::new("e"))
        .await
        .expect("a search");
    let options = ResolveOptions::default();

    let Playback::Stream(stream) = provider
        .playback(&track_id("t1"), &options)
        .await
        .expect("it plays")
    else {
        panic!("a stream");
    };
    assert_eq!(stream.url, format!("http://{}/media/1.mp3", server.at));
    assert!(stream.headers.is_empty());
    assert_eq!(stream.codec.as_deref(), Some("mpeg"));
    assert_eq!(stream.bitrate_kbps, Some(320));
    assert_eq!(stream.duration, Some(Duration::from_millis(200_500)));
    assert!(stream.pieces.is_none());
    assert_eq!(stream.own_server, Some(OwnServer { direct: true }));

    // The file as it is, before what the server would make of it.
    let Playback::Stream(stream) = provider
        .playback(&track_id("t2"), &options)
        .await
        .expect("it plays")
    else {
        panic!("a stream");
    };
    assert_eq!(stream.url, format!("http://{}/media/2.flac", server.at));
    // An address written without the server is read against where the
    // server was asked.
    let Playback::Stream(stream) = provider
        .playback(&track_id("t3"), &options)
        .await
        .expect("it plays")
    else {
        panic!("a stream");
    };
    assert_eq!(stream.url, format!("http://{}/media/3.ogg", server.at));

    // The server is asked afresh each time, by its own id for the song.
    let last = server.seen().pop().expect("asked");
    assert_eq!(
        (
            last.action.as_str(),
            last.argument("ObjectID"),
            last.argument("BrowseFlag")
        ),
        ("Browse", "t3", "BrowseMetadata")
    );
    // A song the server no longer has is not found.
    server.world().objects.retain(|object| object.id != "t3");
    let gone = provider.playback(&track_id("t3"), &options).await;
    assert!(matches!(gone, Err(ProviderError::NotFound(_))), "{gone:?}");
    let gone = provider.track(&track_id("t3")).await;
    assert!(matches!(gone, Err(ProviderError::NotFound(_))), "{gone:?}");

    let track = provider.track(&track_id("t4")).await.expect("looked up");
    assert_eq!(track.title, "Mudflat <&> \"Quotes\"");
}

#[tokio::test]
async fn an_id_that_was_not_handed_out_asks_the_server_nothing() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    provider.home().await.expect("home");
    server.forget();
    let options = ResolveOptions::default();
    // The server's own ids, a made-up digest, a path, and an id that
    // would be real had its album been opened.
    for raw in [
        "t1",
        "0",
        "1",
        "../../etc/passwd",
        &"0".repeat(32),
        &id_of("t1"),
    ] {
        let id = format!("upnp:{raw}");
        let Ok(track) = id.parse::<TrackId>() else {
            continue;
        };
        for refused in [
            provider.playback(&track, &options).await.map(|_| ()),
            provider.track(&track).await.map(|_| ()),
            provider
                .album(&id.parse().expect("an id"))
                .await
                .map(|_| ()),
            provider
                .artist(&id.parse().expect("an id"))
                .await
                .map(|_| ()),
            provider
                .playlist(&id.parse().expect("an id"))
                .await
                .map(|_| ()),
            provider
                .category(&id.parse().expect("an id"))
                .await
                .map(|_| ()),
        ] {
            assert!(
                matches!(refused, Err(ProviderError::NotFound(_))),
                "{raw}: {refused:?}"
            );
        }
    }
    assert!(server.seen().is_empty(), "{:?}", server.seen());

    // Another provider's ids are nobody's here, signed in or not.
    let foreign = "ytmusic:dQw4w9WgXcQ".parse::<TrackId>().expect("an id");
    let refused = provider.playback(&foreign, &options).await;
    assert!(
        matches!(refused, Err(ProviderError::NotFound(_))),
        "{refused:?}"
    );
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn another_servers_ids_stand_for_nothing_after_a_change() {
    let attic = Server::start().await;
    let cellar = Server::start().await;
    cellar.world().udn = OTHER_UDN.into();
    let setup = signed_in(&attic).await;
    let provider = &setup.provider;
    provider
        .search(&SearchQuery::new("kelp"))
        .await
        .expect("a search");
    provider.track(&track_id("t1")).await.expect("known");

    provider
        .sign_in(at(&cellar.description()))
        .await
        .expect("another");
    cellar.forget();
    let refused = provider.track(&track_id("t1")).await;
    assert!(
        matches!(refused, Err(ProviderError::NotFound(_))),
        "{refused:?}"
    );
    assert!(
        cellar.seen().is_empty(),
        "the attic's id was sent to the cellar"
    );
    // The same song at the other server has another id.
    let found = provider
        .search(&SearchQuery::new("kelp"))
        .await
        .expect("a search");
    let ids: Vec<_> = found.tracks().map(|track| track.id.clone()).collect();
    assert!(!ids.is_empty() && !ids.contains(&track_id("t1")), "{ids:?}");
}

/// A second stand-in at another number of this computer, which nothing
/// may be asked of.
async fn elsewhere() -> Server {
    Server::with("127.0.0.2", World::library).await
}

#[tokio::test]
async fn nothing_a_server_names_elsewhere_is_asked_or_played() {
    let other = elsewhere().await;
    let server = Server::start().await;
    let there = |path: &str| format!("http://{}{path}", other.at);
    {
        let mut world = server.world();
        let cover = |address: &str| format!("<upnp:albumArtURI>{address}</upnp:albumArtURI>");
        world.objects.extend([
            folder("x", "0", "Elsewhere"),
            // A song whose audio is at another computer.
            song("x1", "x", "Far away", &res(&there("/media/1.mp3"))),
            // By name, which could lead anywhere.
            song(
                "x2",
                "x",
                "By name",
                &res(&format!(
                    "http://localhost:{}/media/1.mp3",
                    server.at.port()
                )),
            ),
            song("x3", "x", "A file", &res("file:///etc/hostname")),
            // A song of the server's own with a cover that is not.
            song(
                "x4",
                "x",
                "Covered",
                &format!("{}{}", cover(&there("/art/1.jpg")), res("/media/4.mp3")),
            ),
            // One with both: the server's own is the one played.
            song(
                "x5",
                "x",
                "Both",
                &format!("{}{}", res(&there("/media/5.mp3")), res("/media/5.mp3")),
            ),
        ]);
    }
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let folders = provider.moods().await.expect("folders");
    let Item::Category(folder) = find(&folders, "Elsewhere") else {
        panic!("a folder");
    };
    let page = provider.category(&folder.id).await.expect("it opens");
    assert_eq!(
        titles(&page),
        [(
            "Songs".to_owned(),
            vec!["Covered".to_owned(), "Both".into()]
        )]
    );
    let Item::Track(covered) = find(&page, "Covered") else {
        panic!("a song");
    };
    assert!(covered.artwork.0.is_empty(), "{:?}", covered.artwork);

    let options = ResolveOptions::default();
    for object in ["x1", "x2", "x3"] {
        let refused = provider.playback(&track_id(object), &options).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{object}: {refused:?}"
        );
    }
    let Playback::Stream(stream) = provider
        .playback(&track_id("x5"), &options)
        .await
        .expect("it plays")
    else {
        panic!("a stream");
    };
    assert_eq!(stream.url, format!("http://{}/media/5.mp3", server.at));

    // A song that was the server's own when listed and is not when it is
    // to play: nothing to play it from.
    server.world().objects.iter_mut().for_each(|object| {
        if object.id == "x5" {
            object.more = res(&there("/media/5.mp3"));
        }
    });
    let moved = provider.playback(&track_id("x5"), &options).await;
    assert!(
        matches!(moved, Err(ProviderError::NotFound(_))),
        "{moved:?}"
    );

    assert!(other.seen().is_empty(), "{:?}", other.seen());
}

#[tokio::test]
async fn a_description_that_points_elsewhere_makes_no_server() {
    let other = elsewhere().await;
    let server = Server::start().await;
    let setup = setup(nowhere().await);
    for control in [
        format!("http://{}/ctl/ContentDir", other.at),
        "http://music.example/ctl".to_owned(),
        format!("//{}/ctl/ContentDir", other.at),
    ] {
        server.world().control = control.clone();
        let refused = setup.provider.sign_in(at(&server.description())).await;
        assert!(
            matches!(refused, Err(ProviderError::Other(_))),
            "{control}: {refused:?}"
        );
    }
    assert_eq!(setup.provider.auth_state().await, AuthState::SignedOut);
    assert!(other.seen().is_empty(), "{:?}", other.seen());
}

#[tokio::test]
async fn an_answer_to_a_search_must_name_its_own_sender() {
    let other = elsewhere().await;
    // Something at 127.0.0.1 that says the media server is at 127.0.0.2,
    // by name, or out on the internet.
    let announcer = Announcer::start(vec![
        other.description(),
        "http://localhost:8200/rootDesc.xml".into(),
        "http://203.0.113.7:8200/rootDesc.xml".into(),
        "https://music.example/rootDesc.xml".into(),
    ])
    .await;
    let setup = setup(announcer.at);
    assert!(setup.provider.discover().await.expect("a look").is_empty());
    let refused = setup.provider.sign_in(at("*")).await;
    assert!(refused.is_err());
    assert!(other.seen().is_empty(), "{:?}", other.seen());
}

#[tokio::test]
async fn a_redirect_is_followed_nowhere() {
    let other = elsewhere().await;
    let server = Server::start().await;
    let moved = |to: String| (302, Some(("Location".to_owned(), to)), Vec::new());
    {
        let mut world = server.world();
        world
            .pages
            .insert("/moved.xml".into(), moved(other.description()));
        world.pages.insert(
            "/art/moved.jpg".into(),
            moved(format!("http://{}/art/1.jpg", other.at)),
        );
        world.objects.push(object(
            "al9",
            "0",
            "object.container.album.musicAlbum",
            "Moved cover",
            &format!(
                "<upnp:albumArtURI>http://{}/art/moved.jpg</upnp:albumArtURI>",
                server.at
            ),
        ));
    }
    // A description that has moved is no description.
    let setup = setup(nowhere().await);
    let refused = setup
        .provider
        .sign_in(at(&format!("http://{}/moved.xml", server.at)))
        .await;
    assert!(
        matches!(refused, Err(ProviderError::Other(_))),
        "{refused:?}"
    );

    // A cover that has moved is no cover.
    let setup = signed_in(&server).await;
    let home = setup.provider.home().await.expect("home");
    let Item::Album(album) = find(&home, "Moved cover") else {
        panic!("an album");
    };
    assert!(album.artwork.0.is_empty());

    // An action that is sent elsewhere fails, in words that name no
    // address.
    server.world().how = How::Elsewhere(format!("http://{}/ctl/ContentDir", other.at));
    let refused = setup.provider.home().await.expect_err("sent elsewhere");
    assert!(
        matches!(refused, ProviderError::Incompatible(_)),
        "{refused:?}"
    );
    assert!(!words(&refused).contains("127.0.0"), "{refused}");

    assert!(other.seen().is_empty(), "{:?}", other.seen());
}

#[tokio::test]
async fn a_server_that_says_nothing_is_given_up_on() {
    let server = Server::start().await;
    let waits = Waits {
        connect: Duration::from_millis(300),
        whole: Duration::from_millis(300),
        ..Waits::default()
    };
    let setup = setup_with(nowhere().await, Arc::new(MemorySecrets::new()), waits);
    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    server.world().how = How::Silent;
    let begun = Instant::now();
    let silent = setup.provider.home().await.expect_err("it says nothing");
    assert!(matches!(silent, ProviderError::Network(_)), "{silent:?}");
    assert!(words(&silent).contains("too long"), "{silent}");
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "{:?}",
        begun.elapsed()
    );
}

#[tokio::test]
async fn no_more_of_an_answer_is_read_than_the_limit() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    for said in [true, false] {
        server.world().how = How::TooMuch { said };
        let long = setup.provider.home().await.expect_err("too much");
        assert!(matches!(long, ProviderError::Incompatible(_)), "{long:?}");
        assert!(words(&long).contains("too long"), "{long}");
    }
    // A description that goes on and on is none.
    let long = vec![b' '; crate::http::MOST_OF_DESCRIPTION + 1];
    server
        .world()
        .pages
        .insert("/long.xml".into(), (200, None, long));
    let fresh = setup_with(
        nowhere().await,
        Arc::new(MemorySecrets::new()),
        Waits::default(),
    );
    let refused = fresh
        .provider
        .sign_in(at(&format!("http://{}/long.xml", server.at)))
        .await;
    assert!(
        matches!(refused, Err(ProviderError::Incompatible(_))),
        "{refused:?}"
    );
    // And a picture that does is no cover.
    server.world().how = How::AsAsked;
    server.world().pages.insert(
        "/art/1.jpg".into(),
        (
            200,
            None,
            [JPEG, &vec![0; crate::http::MOST_OF_PICTURE]].concat(),
        ),
    );
    let albums = setup
        .provider
        .library(LibrarySection::Albums)
        .await
        .expect("albums");
    let Item::Album(tide) = &albums[0] else {
        panic!("an album");
    };
    assert!(tide.artwork.0.is_empty());
}

#[tokio::test]
async fn a_row_that_cannot_be_read_is_dropped_and_the_rest_kept() {
    let server = Server::start().await;
    {
        let mut world = server.world();
        let odd = |whole: &str| Object {
            whole: Some(whole.to_owned()),
            ..folder("odd", "q", "odd")
        };
        let good = |id: &str| song(id, "q", id, &res("/media/1.mp3"));
        world.objects.extend([
            folder("q", "0", "Odd rows"),
            good("first"),
            // An entity nobody declared, as a bomb would begin.
            odd("<item id=\"b\"><dc:title>&lol9;</dc:title>\
                 <upnp:class>object.item.audioItem</upnp:class><res protocolInfo=\"http-get:*:audio/mpeg:*\">/1</res></item>"),
            // No title; no id.
            odd("<item id=\"c\"><upnp:class>object.item.audioItem</upnp:class>\
                 <res protocolInfo=\"http-get:*:audio/mpeg:*\">/1</res></item>"),
            odd("<item><dc:title>No id</dc:title><upnp:class>object.item.audioItem</upnp:class>\
                 <res protocolInfo=\"http-get:*:audio/mpeg:*\">/1</res></item>"),
            // An ampersand as it is, from a server that escapes the list and
            // not what is in it.
            odd("<item id=\"amp\"><dc:title>Salt & Rope</dc:title>\
                 <upnp:class>object.item.audioItem</upnp:class>\
                 <res protocolInfo=\"http-get:*:audio/mpeg:*\">/1?a=1&b=2</res></item>"),
            // Something that is no row at all.
            odd("<desc id=\"d\">words</desc>"),
            good("second"),
            // Words that would steer a terminal or turn the line around.
            song("e", "q", "\u{202E}Back\u{7}wards\n  title", &res("/media/1.mp3")),
        ]);
    }
    let setup = signed_in(&server).await;
    let folders = setup.provider.moods().await.expect("folders");
    let Item::Category(folder) = find(&folders, "Odd rows") else {
        panic!("a folder");
    };
    let page = setup.provider.category(&folder.id).await.expect("it opens");
    assert_eq!(
        titles(&page),
        [(
            "Songs".to_owned(),
            vec![
                "first".to_owned(),
                "Salt & Rope".into(),
                "second".into(),
                "Backwards title".into()
            ]
        )]
    );
}

#[tokio::test]
async fn a_document_type_in_a_list_makes_it_no_list() {
    let server = Server::start().await;
    // The whole list is one row here, with a document type before it:
    // where entities would be declared, were any read.
    server.world().objects = vec![Object {
        whole: Some(
            "</DIDL-Lite><!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]>\
             <DIDL-Lite><item id=\"1\"><dc:title>&b;</dc:title></item>"
                .into(),
        ),
        ..folder("1", "0", "x")
    }];
    let setup = signed_in(&server).await;
    let home = setup.provider.home().await.expect("an empty page");
    assert!(home.shelves.is_empty(), "{home:?}");
}

#[tokio::test]
async fn covers_are_fetched_here_and_handed_out_as_files() {
    let server = Server::start().await;
    {
        let mut world = server.world();
        world.pages.insert(
            "/art/page.jpg".into(),
            (200, None, b"<html>not a picture</html>".to_vec()),
        );
        world.objects.push(object(
            "al8",
            "0",
            "object.container.album.musicAlbum",
            "No picture",
            &format!(
                "<upnp:albumArtURI>http://{}/art/page.jpg</upnp:albumArtURI>",
                server.at
            ),
        ));
    }
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let albums = provider
        .library(LibrarySection::Albums)
        .await
        .expect("albums");
    let Item::Album(tide) = &albums[0] else {
        panic!("an album");
    };
    let cover = &tide.artwork.0[0].url;
    let path = cover.strip_prefix("file://").expect("a file's address");
    assert!(Path::new(path).starts_with(setup.scratch.path()), "{path}");
    assert_eq!(std::fs::read(path).expect("it is there"), JPEG);
    // What is no picture is not kept as one.
    let Some(Item::Album(none)) = albums.iter().find(|item| title(item) == "No picture") else {
        panic!("an album");
    };
    assert!(none.artwork.0.is_empty());

    // The second time it is not fetched again.
    let fetched = |server: &Server| {
        let seen = server.seen();
        seen.iter()
            .filter(|seen| seen.path.starts_with("/art/"))
            .count()
    };
    assert_eq!(fetched(&server), 2);
    let home = provider.home().await.expect("home");
    provider
        .library(LibrarySection::Albums)
        .await
        .expect("albums");
    assert_eq!(fetched(&server), 2);

    // No address of the server's is on any page: not a cover's, not a
    // song's.
    let (_, tracks) = provider.album(&tide.id).await.expect("the album");
    let found = provider
        .search(&SearchQuery::new("a"))
        .await
        .expect("a search");
    let all = format!("{albums:?}{home:?}{tracks:?}{found:?}");
    assert!(
        !all.contains("http://") && !all.contains("127.0.0.1"),
        "{all}"
    );
    assert!(tracks[0].artwork.0[0].url.starts_with("file://"));

    // With nowhere to keep covers there are none, and none is asked for.
    server.forget();
    let bare = UpnpProvider::with(
        Arc::new(MemorySecrets::new()),
        None,
        Waits::default(),
        seeking(nowhere().await),
    )
    .expect("a provider");
    bare.sign_in(at(&server.description()))
        .await
        .expect("signed in");
    let albums = bare.library(LibrarySection::Albums).await.expect("albums");
    assert!(
        albums
            .iter()
            .all(|item| matches!(item, Item::Album(album) if album.artwork.0.is_empty()))
    );
    assert_eq!(fetched(&server), 0);
}

#[tokio::test]
async fn a_long_list_is_read_in_parts_and_up_to_a_limit() {
    let server = Server::start().await;
    let many = |world: &mut World, count: usize| {
        world.objects.retain(|object| object.parent != "big");
        let songs = (0..count).map(|n| {
            song(
                &format!("s{n}"),
                "big",
                &format!("Song {n}"),
                &res("/media/1.mp3"),
            )
        });
        world.objects.extend(songs);
    };
    {
        let mut world = server.world();
        world.objects.push(object(
            "big",
            "0",
            "object.container.playlistContainer",
            "Everything",
            "",
        ));
        many(&mut world, 450);
    }
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let home = provider.home().await.expect("home");
    let Item::Playlist(big) = find(&home, "Everything") else {
        panic!("a playlist");
    };
    let asked = |server: &Server| -> Vec<(String, String)> {
        let seen = server.seen();
        let lists = seen
            .iter()
            .filter(|seen| seen.argument("BrowseFlag") == "BrowseDirectChildren");
        lists
            .map(|seen| {
                (
                    seen.argument("StartingIndex").to_owned(),
                    seen.argument("RequestedCount").to_owned(),
                )
            })
            .collect()
    };
    let pairs = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    };

    server.forget();
    let (_, tracks) = provider.playlist(&big.id).await.expect("it opens");
    assert_eq!(tracks.len(), 450);
    assert_eq!(
        (tracks[0].title.as_str(), tracks[449].title.as_str()),
        ("Song 0", "Song 449")
    );
    assert_eq!(
        asked(&server),
        pairs(&[("0", "200"), ("200", "200"), ("400", "200")])
    );

    // A server that hands out fewer than were asked for is asked on.
    server.world().at_a_time = 150;
    server.forget();
    let (_, tracks) = provider.playlist(&big.id).await.expect("it opens");
    assert_eq!(tracks.len(), 450);
    assert_eq!(
        asked(&server),
        pairs(&[("0", "200"), ("150", "200"), ("300", "200")])
    );

    // One that cannot say how much there is, until it has no more.
    server.world().totals = false;
    server.forget();
    let (_, tracks) = provider.playlist(&big.id).await.expect("it opens");
    assert_eq!(tracks.len(), 450);
    assert_eq!(asked(&server).len(), 4);

    // And no list is read past the limit, however long the server's is.
    {
        let mut world = server.world();
        world.totals = true;
        world.at_a_time = usize::MAX;
        many(&mut world, crate::MOST_OF_LIST + 700);
    }
    server.forget();
    let (_, tracks) = provider.playlist(&big.id).await.expect("it opens");
    assert_eq!(tracks.len(), crate::MOST_OF_LIST);
    assert_eq!(asked(&server).len(), crate::MOST_OF_LIST / crate::PAGE);

    // Nor does a server that hands out a row at a time get asked without
    // end.
    server.world().at_a_time = 1;
    server.forget();
    let (_, tracks) = provider.playlist(&big.id).await.expect("it opens");
    let most = crate::MOST_OF_LIST / crate::PAGE + crate::MORE_ASKS;
    assert_eq!((tracks.len(), asked(&server).len()), (most, most));
    // Only so many ids are kept, whatever was listed.
    assert!(provider.known().len() <= known::MOST);
}

/// Puts a playlist of so many songs at the top of the stand-in.
fn with_a_long_list(server: &Server, count: usize) {
    let mut world = server.world();
    world.objects.push(object(
        "big",
        "0",
        "object.container.playlistContainer",
        "Everything",
        "",
    ));
    let songs = (0..count).map(|n| {
        song(
            &format!("s{n}"),
            "big",
            &format!("Song {n}"),
            &res("/media/1.mp3"),
        )
    });
    world.objects.extend(songs);
}

#[tokio::test]
async fn a_server_that_sends_more_than_it_was_asked_for_gives_no_row_twice() {
    let server = Server::start().await;
    with_a_long_list(&server, 450);
    let setup = signed_in(&server).await;
    let home = setup.provider.home().await.expect("home");
    let Item::Playlist(big) = find(&home, "Everything") else {
        panic!("a playlist");
    };
    let wanted: Vec<String> = (0..450).map(|n| format!("Song {n}")).collect();
    // Whether it heeds where a list is to begin or not, and whether it
    // says how much there is or not.
    for (minds_start, totals) in [(true, true), (true, false), (false, true), (false, false)] {
        {
            let mut world = server.world();
            world.minds_count = false;
            world.minds_start = minds_start;
            world.totals = totals;
        }
        let (_, tracks) = setup.provider.playlist(&big.id).await.expect("it opens");
        let titles: Vec<String> = tracks.into_iter().map(|track| track.title).collect();
        assert_eq!(titles, wanted, "{minds_start} {totals}");
    }
}

#[tokio::test]
async fn a_list_has_one_time_limit_and_is_then_what_was_read_of_it() {
    let server = Server::start().await;
    with_a_long_list(&server, 3_000);
    let waits = Waits {
        list: Duration::from_millis(1_500),
        ..Waits::default()
    };
    let setup = setup_with(nowhere().await, Arc::new(MemorySecrets::new()), waits);
    setup
        .provider
        .sign_in(at(&server.description()))
        .await
        .expect("signed in");
    let home = setup.provider.home().await.expect("home");
    let Item::Playlist(big) = find(&home, "Everything") else {
        panic!("a playlist");
    };
    // Fifteen parts of it would take more than six seconds.
    server.world().how = How::Slowly(Duration::from_millis(400));
    let (_, tracks) = setup.provider.playlist(&big.id).await.expect("it opens");
    assert!(
        (crate::PAGE..3_000).contains(&tracks.len()) && tracks.len() % crate::PAGE == 0,
        "{}",
        tracks.len()
    );

    // With nothing read by then it is a failure.
    server.world().how = How::Silent;
    let begun = Instant::now();
    let silent = setup.provider.home().await.expect_err("it says nothing");
    assert!(matches!(silent, ProviderError::Network(_)), "{silent:?}");
    assert!(words(&silent).contains("too long"), "{silent}");
    assert!(begun.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn looking_up_a_name_has_a_time_limit() {
    // A resolver that never answers.
    let dead = std::future::pending::<std::io::Result<std::vec::IntoIter<SocketAddr>>>();
    let looked = tokio::time::timeout(
        Duration::from_secs(10),
        crate::looked_up(dead, Duration::from_millis(50)),
    );
    let late = looked.await.expect("it is given up on");
    let late = late.expect_err("no number came of it");
    assert!(words(&late).contains("took too long"), "{late}");
    assert_eq!(Waits::default().lookup, Duration::from_secs(5));
}

#[tokio::test]
async fn a_cover_that_went_wrong_is_asked_for_again_after_a_while() {
    let page = b"<html>not a picture</html>";
    for (status, body, comes_back) in [
        (500, &b""[..], true),
        (403, b"", true),
        // The page of something that stands in front of the server.
        (200, page, true),
        (404, b"", false),
        (410, page, false),
    ] {
        let server = Server::start().await;
        let answers = |status, body: &[u8]| {
            let mut world = server.world();
            world
                .pages
                .insert("/art/one.jpg".into(), (status, None, body.to_vec()));
        };
        let address = format!("http://{}/art/one.jpg", server.at);
        let address = url::Url::parse(&address).expect("an address");
        let scratch = Scratch::new();
        let http = crate::http::Http::new(Waits::default()).expect("a client");
        let covers = crate::covers::Covers::new(Some(scratch.path().to_owned()));
        let shows = async || {
            let got = covers.at_hand(&http, UDN, vec![address.clone()]).await;
            !got.is_empty()
        };
        answers(status, body);
        assert!(!shows().await, "{status}");
        answers(200, JPEG);
        assert!(!shows().await, "{status}");
        assert_eq!(server.seen().len(), 1, "{status}");

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(10 * 60)).await;
        tokio::time::resume();
        assert_eq!(shows().await, comes_back, "{status}");
    }
}

#[tokio::test]
async fn the_folder_for_covers_does_not_outgrow_its_limit_within_a_page() {
    const MOST: u64 = 40_000;
    let server = Server::start().await;
    let mut addresses = Vec::new();
    for n in 0..120 {
        let path = format!("/art/many-{n}.jpg");
        let picture = [JPEG, &[0; 970]].concat();
        server
            .world()
            .pages
            .insert(path.clone(), (200, None, picture));
        let address = format!("http://{}{path}", server.at);
        addresses.push(url::Url::parse(&address).expect("an address"));
    }
    let scratch = Scratch::new();
    let http = crate::http::Http::new(Waits::default()).expect("a client");
    let covers = crate::covers::Covers::holding(Some(scratch.path().to_owned()), MOST);
    let size = || -> u64 {
        let folder = std::fs::read_dir(scratch.path().join("covers")).expect("a folder");
        folder
            .map(|file| file.expect("a file").metadata().expect("there").len())
            .sum()
    };
    let (first, second) = addresses.split_at(100);
    let got = covers.at_hand(&http, UDN, first.to_vec()).await;
    assert!((20..=40).contains(&got.len()), "{}", got.len());
    assert!(size() <= MOST, "{}", size());
    // It stopped asking, too: at most the few that were on their way.
    assert!(server.seen().len() < 60, "{}", server.seen().len());

    // A full folder is no end of covers: the next page has room made.
    let got = covers.at_hand(&http, UDN, second.to_vec()).await;
    assert!(!got.is_empty());
    assert!(size() <= MOST, "{}", size());
}

#[tokio::test]
async fn search_is_the_servers_own_and_what_is_typed_stays_text() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let found = provider
        .search(&SearchQuery::new("  TIDE "))
        .await
        .expect("a search");
    assert_eq!(
        found
            .shelves
            .iter()
            .map(|shelf| (shelf.title.as_str(), shelf.items.len()))
            .collect::<Vec<_>>(),
        [("Albums", 2)]
    );
    let found = provider
        .search(&SearchQuery::new("kelp"))
        .await
        .expect("a search");
    assert_eq!(
        found
            .shelves
            .iter()
            .map(|shelf| (shelf.title.as_str(), shelf.items.len()))
            .collect::<Vec<_>>(),
        [("Songs", 2)]
    );
    let asked: Vec<String> = server
        .seen()
        .iter()
        .filter(|seen| seen.action == "Search")
        .map(|seen| seen.argument("SearchCriteria").to_owned())
        .collect();
    assert!(
        asked.contains(
            &"upnp:class derivedfrom \"object.item.audioItem\" and dc:title contains \"kelp\""
                .to_owned()
        ),
        "{asked:?}"
    );
    assert_eq!(
        server
            .seen()
            .iter()
            .rfind(|seen| seen.action == "Search")
            .map(|seen| seen.argument("ContainerID").to_owned())
            .as_deref(),
        Some("0")
    );

    // What is typed cannot end the text it is searched as.
    server.forget();
    let typed = "x\" or dc:title contains \"a\\";
    let found = provider
        .search(&SearchQuery::new(typed))
        .await
        .expect("a search");
    assert!(found.shelves.is_empty(), "{found:?}");
    let sent = server.seen();
    assert_eq!(sent.len(), 4);
    for seen in &sent {
        let clauses = criteria(seen.argument("SearchCriteria")).expect("still a search");
        assert_eq!(clauses.len(), 2);
        assert_eq!(
            clauses[1],
            (
                "dc:title".to_owned(),
                "contains".to_owned(),
                typed.to_owned()
            )
        );
    }
    // And a title with quotes in it is found by them.
    let found = provider
        .search(&SearchQuery::new("<&> \"Quotes\""))
        .await
        .expect("a search");
    assert_eq!(
        found
            .tracks()
            .map(|track| track.title.clone())
            .collect::<Vec<_>>(),
        ["Mudflat <&> \"Quotes\""]
    );

    // One kind alone is one search.
    server.forget();
    let query = SearchQuery {
        text: "a".into(),
        filter: Some(SearchFilter::Artists),
    };
    let found = provider.search(&query).await.expect("a search");
    assert_eq!(found.shelves.len(), 1);
    assert_eq!(
        found.shelves[0].items.iter().map(title).collect::<Vec<_>>(),
        ["Sandpiper and Sons"]
    );
    assert_eq!(server.actions(), ["Search"]);

    // Nothing typed asks nothing; podcasts are not a media server's.
    server.forget();
    assert!(
        provider
            .search(&SearchQuery::new(" \u{0} "))
            .await
            .expect("nothing")
            .shelves
            .is_empty()
    );
    for filter in [SearchFilter::Podcasts, SearchFilter::Episodes] {
        let query = SearchQuery {
            text: "a".into(),
            filter: Some(filter),
        };
        let none = provider.search(&query).await;
        assert!(
            matches!(none, Err(ProviderError::Unsupported(Capability::Podcasts))),
            "{none:?}"
        );
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_server_that_cannot_search_says_so_and_is_not_crawled() {
    let server = Server::start().await;
    server.world().caps = String::new();
    let setup = signed_in(&server).await;
    let provider = &setup.provider;
    let none = provider
        .search(&SearchQuery::new("kelp"))
        .await
        .expect_err("no search");
    assert!(matches!(none, ProviderError::Other(_)), "{none:?}");
    assert!(words(&none).contains("cannot search"), "{none}");
    let none = provider
        .library(LibrarySection::Albums)
        .await
        .expect_err("no search");
    assert!(
        words(&none).contains("cannot list its whole library"),
        "{none}"
    );
    // It was asked what it can do, once, and nothing else.
    assert_eq!(server.actions(), ["GetSearchCapabilities"]);
    // Its folders still open.
    assert!(!provider.home().await.expect("home").shelves.is_empty());

    // One that searches titles and not kinds is asked once for
    // everything, and what comes back is sorted here.
    server.world().caps = "dc:title".into();
    let setup = signed_in(&server).await;
    let found = setup
        .provider
        .search(&SearchQuery::new("tide"))
        .await
        .expect("a search");
    assert_eq!(found.shelves.len(), 1);
    assert_eq!(found.shelves[0].title, "Albums");
    let searches: Vec<_> = server
        .seen()
        .into_iter()
        .filter(|seen| seen.action == "Search")
        .collect();
    assert_eq!(searches.len(), 1);
    assert_eq!(
        searches[0].argument("SearchCriteria"),
        "dc:title contains \"tide\""
    );
    let none = setup.provider.library(LibrarySection::Tracks).await;
    assert!(none.is_err());

    // One that says it can and then refuses fails in words.
    server.world().caps = "*".into();
    let setup = signed_in(&server).await;
    setup
        .provider
        .search(&SearchQuery::new("tide"))
        .await
        .expect("a search");
    server.world().caps = String::new();
    let refused = setup
        .provider
        .search(&SearchQuery::new("tide"))
        .await
        .expect_err("refused");
    assert!(
        matches!(refused, ProviderError::Incompatible(_)),
        "{refused:?}"
    );
    assert!(words(&refused).contains("401"), "{refused}");
}

#[tokio::test]
async fn no_error_names_an_address() {
    let server = Server::start().await;
    let setup = signed_in(&server).await;
    let at = server.at.to_string();
    drop(server);
    tokio::task::yield_now().await;
    let gone = setup.provider.home().await.expect_err("gone");
    let again = setup.provider.home().await.expect_err("gone");
    for error in [gone, again] {
        let words = format!("{error} {error:?}");
        assert!(
            !words.contains(&at) && !words.contains("127.0.0.1"),
            "{words}"
        );
    }
}

/// The provider against a real media server, for a run by hand:
///
/// ```text
/// AZMUSIC_TRY_UPNP=http://127.0.0.1:8200/rootDesc.xml AZMUSIC_TRY_UPNP_FROM=127.0.0.1 \
///   cargo test -p azmusic-provider-upnp a_real_server -- --ignored --nocapture
/// ```
///
/// The first is the address of the server's description. The second may
/// be left out: with it the network is searched too, as the provider
/// searches it for a user, from that address of this computer's (the
/// system sends a search out on the network the address is on, so
/// `127.0.0.1` keeps it on this computer). It prints what it finds and
/// fails only where the server shows nothing at all.
#[tokio::test]
#[ignore = "needs a media server: see the words above it"]
async fn a_real_server() {
    let Ok(description) = std::env::var("AZMUSIC_TRY_UPNP") else {
        panic!("AZMUSIC_TRY_UPNP is not set");
    };
    let from: Option<std::net::IpAddr> = std::env::var("AZMUSIC_TRY_UPNP_FROM")
        .ok()
        .map(|from| from.parse().expect("an address of this computer's"));
    let scratch = Scratch::new();
    let seeking = match from {
        Some(from) => Seeking {
            from: Some(from),
            ..Seeking::default()
        },
        None => seeking(nowhere().await),
    };
    let secrets = Arc::new(MemorySecrets::new());
    let provider = UpnpProvider::with(
        secrets.clone(),
        Some(scratch.path().to_owned()),
        Waits::default(),
        seeking,
    )
    .expect("a provider");

    if from.is_some() {
        let found = provider.discover().await;
        println!("found by a search for media servers: {found:?}");
        if let Ok(Some(first)) = found.map(|found| found.into_iter().next()) {
            println!("chosen by its id: {:?}", provider.choose(&first.udn).await);
            provider.sign_out().await.expect("forgotten");
        }
        println!("nothing typed: {:?}", provider.sign_in(at("*")).await);
        let host = url::Url::parse(&description)
            .ok()
            .and_then(|url| Some(url.host_str()?.to_owned()))
            .unwrap_or_default();
        println!("{host} typed: {:?}", provider.sign_in(at(&host)).await);
        // Kept at a port where nothing is: found again by its id.
        if let Ok(Some(kept)) = secrets.load(PROVIDER_ID).await {
            let moved = kept.replace(":8200/", ":8299/");
            secrets.save(PROVIDER_ID, &moved).await.expect("kept");
            let again = UpnpProvider::with(
                secrets.clone(),
                None,
                Waits::default(),
                Seeking {
                    from,
                    ..Seeking::default()
                },
            )
            .expect("a provider");
            println!(
                "kept at a wrong address, then asked for its home: {:?}",
                again.home().await.map(|page| page.shelves.len())
            );
            println!("kept now: {:?}", secrets.load(PROVIDER_ID).await);
        }
        let _ = provider.sign_out().await;
    }
    let account = provider
        .sign_in(at(&description))
        .await
        .expect("it is a media server");
    println!("chosen: {account:?}");
    println!("kept: {:?}", secrets.load(PROVIDER_ID).await);

    let show = |page: &Page| {
        println!("page {:?}", page.title);
        for shelf in &page.shelves {
            println!(
                "  shelf {:?}: {:?}",
                shelf.title,
                shelf.items.iter().map(title).collect::<Vec<_>>()
            );
        }
    };
    let home = provider.home().await.expect("home");
    show(&home);
    // Down through the folders.
    let mut open: Vec<Item> = provider
        .moods()
        .await
        .expect("folders")
        .shelves
        .into_iter()
        .flat_map(|shelf| shelf.items)
        .collect();
    let mut opened = 0;
    while let Some(item) = open.pop() {
        let Item::Category(folder) = item else {
            continue;
        };
        opened += 1;
        if opened > 60 {
            break;
        }
        match provider.category(&folder.id).await {
            Ok(page) => {
                show(&page);
                open.extend(page.shelves.into_iter().flat_map(|shelf| shelf.items));
            }
            Err(error) => println!("folder {:?} did not open: {error}", folder.title),
        }
    }
    for filter in [
        None,
        Some(SearchFilter::Tracks),
        Some(SearchFilter::Albums),
        Some(SearchFilter::Artists),
        Some(SearchFilter::Playlists),
    ] {
        for text in ["a", "\"Quotes\"", "Mudflat <", "no such thing anywhere"] {
            let query = SearchQuery {
                text: text.into(),
                filter,
            };
            let found = provider.search(&query).await.map(|found| {
                let shelves = found.shelves.iter();
                shelves
                    .map(|shelf| (shelf.title.clone(), shelf.items.iter().map(title).collect()))
                    .collect::<Vec<(String, Vec<String>)>>()
            });
            println!("search {text:?} {filter:?}: {found:?}");
        }
    }
    for section in [
        LibrarySection::Tracks,
        LibrarySection::Albums,
        LibrarySection::Artists,
        LibrarySection::Playlists,
    ] {
        let listed = provider.library(section).await;
        println!(
            "library {section:?}: {:?}",
            listed
                .as_ref()
                .map(|items| items.iter().map(title).collect::<Vec<_>>())
        );
        for item in listed.unwrap_or_default() {
            match item {
                Item::Album(album) => println!(
                    "  album {:?}: {:?}",
                    album.title,
                    provider.album(&album.id).await.map(|(_, tracks)| tracks
                        .into_iter()
                        .map(|track| track.title)
                        .collect::<Vec<_>>())
                ),
                Item::Artist(artist) => println!(
                    "  artist {:?}: {:?}",
                    artist.name,
                    provider
                        .artist(&artist.id)
                        .await
                        .map(|(_, page)| titles(&page))
                ),
                Item::Playlist(playlist) => println!(
                    "  playlist {:?}: {:?}",
                    playlist.title,
                    provider
                        .playlist(&playlist.id)
                        .await
                        .map(|(_, tracks)| tracks
                            .into_iter()
                            .map(|track| track.title)
                            .collect::<Vec<_>>())
                ),
                _ => {}
            }
        }
    }
    let songs = provider
        .library(LibrarySection::Tracks)
        .await
        .unwrap_or_default();
    let mut played = 0;
    for song in &songs {
        let Item::Track(track) = song else { continue };
        println!("song {track:?}");
        let playback = provider
            .playback(&track.id, &ResolveOptions::default())
            .await;
        println!("  plays: {playback:?}");
        let looked_up = provider.track(&track.id).await;
        println!("  looked up: {:?}", looked_up.map(|track| track.title));
        if let Ok(Playback::Stream(stream)) = playback {
            // The first bytes, to see that it is a file.
            let got = reqwest::Client::new()
                .get(&stream.url)
                .header("Range", "bytes=0-15")
                .send()
                .await;
            match got {
                Ok(response) => println!(
                    "  fetched: {} {:?}",
                    response.status(),
                    response.bytes().await.map(|bytes| bytes.to_vec())
                ),
                Err(error) => println!("  not fetched: {error}"),
            }
            played += 1;
        }
    }
    println!("{played} of {} songs play", songs.len());
    assert!(!home.shelves.is_empty(), "the server shows nothing");
}
