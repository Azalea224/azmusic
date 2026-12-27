// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for archive.org.
//!
//! The descriptions it gives are real replies of 2026-12-26 cut down to a
//! few files. Bands, labels and titles are as recorded; who uploaded,
//! taped or transferred something is made up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use azmusic_provider::testkit::check_conformance;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// A concert that may be saved, one for listening only, and a release.
const CONCERT: &str = "AC2018-05-12";
const STREAM_ONLY: &str = "gd1987-05-03.sbd.wrenn.16175.sbeok.shnf";
const RELEASE: &str = "45rpm0392010NamelessDancers-RainCafe";
const BAND: &str = "ActCasual";
/// Something the archive has that is in neither collection.
const ELSEWHERE: &str = "a-shellac-record";

const PICTURE: &[u8] = b"\xff\xd8\xff\xe0 a made-up cover";

/// A folder of a test's own, gone when the test is.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-archive-{}-{made}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).expect("a scratch folder");
        Self(path)
    }

    fn target(&self) -> SaveTarget {
        SaveTarget::new(&self.0, "abc").expect("a target")
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .expect("the folder is there")
            .map(|entry| {
                let name = entry.expect("an entry").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One answer, as it goes over the line.
#[derive(Clone)]
struct Raw {
    status: u16,
    headers: String,
    /// The length it says it has, when that is not the truth.
    length: Option<usize>,
    body: Vec<u8>,
    /// Whether it sends all that and then neither more nor the end.
    hangs: bool,
}

impl Raw {
    fn new(status: u16, kind: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: format!("Content-Type: {kind}\r\n"),
            length: None,
            body: body.into(),
            hangs: false,
        }
    }

    fn json(value: &Value) -> Self {
        Self::new(200, "application/json", value.to_string())
    }

    fn moved(to: &str) -> Self {
        let mut raw = Self::new(302, "text/html", "");
        raw.headers.push_str(&format!("Location: {to}\r\n"));
        raw
    }

    async fn send(&self, stream: &mut TcpStream) -> std::io::Result<()> {
        let head = format!(
            "HTTP/1.1 {} Whatever\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
            self.status,
            self.headers,
            self.length.unwrap_or(self.body.len())
        );
        stream.write_all(head.as_bytes()).await?;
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
    b"ID3\x04".iter().copied().chain(sound).collect()
}

/// A stand-in for the archive, which goes with the test's runtime.
struct Archive {
    base: Url,
    /// Paths that are answered otherwise than usual.
    instead: Arc<Mutex<HashMap<String, Raw>>>,
    /// Every request, as its path and query with the escapes taken out.
    seen: Arc<Mutex<Vec<String>>>,
}

impl Archive {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = listener.local_addr().expect("an address");
        let archive = Self {
            base: Url::parse(&format!("http://{address}/")).expect("an address"),
            instead: Arc::default(),
            seen: Arc::default(),
        };
        let (instead, seen) = (archive.instead.clone(), archive.seen.clone());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (instead, seen) = (instead.clone(), seen.clone());
                tokio::spawn(async move {
                    let head = head_of(&mut stream).await;
                    assert!(
                        head.to_ascii_lowercase()
                            .contains(&format!("\r\nuser-agent: {}\r\n", http::USER_AGENT)),
                        "a request does not say whose it is: {head}"
                    );
                    let target = head.split(' ').nth(1).expect("a target");
                    let url = Url::parse(&format!("http://stand-in{target}")).expect("a target");
                    let query: Vec<String> =
                        url.query_pairs().map(|(k, v)| format!("{k}={v}")).collect();
                    let path = url.path().to_owned();
                    let line = format!("{path}?{}", query.join("&"));
                    seen.lock().expect("not poisoned").push(line);
                    let set = instead.lock().expect("not poisoned").get(&path).cloned();
                    let _ = set.unwrap_or_else(|| usual(&url)).send(&mut stream).await;
                });
            }
        });
        archive
    }

    fn provider(&self) -> ArchiveProvider {
        ArchiveProvider::with(Http::asking(self.base.clone()).expect("a client"))
            .expect("a provider")
    }

    fn set(&self, path: &str, raw: Raw) {
        let mut instead = self.instead.lock().expect("not poisoned");
        instead.insert(path.to_owned(), raw);
    }

    /// The requests since this was last asked.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.seen.lock().expect("not poisoned"))
    }
}

async fn head_of(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.windows(4).any(|four| four == b"\r\n\r\n") {
        let mut chunk = [0; 4096];
        match stream.read(&mut chunk).await {
            Ok(got) if got > 0 => bytes.extend_from_slice(&chunk[..got]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("a fixture is JSON")
}

/// What the archive answers when nothing is wrong.
fn usual(url: &Url) -> Raw {
    let path: Vec<&str> = url.path_segments().expect("a path").collect();
    match path.as_slice() {
        ["advancedsearch.php"] => found(url),
        ["metadata", CONCERT] => Raw::json(&fixture(include_str!("fixtures/concert.json"))),
        ["metadata", STREAM_ONLY] => Raw::json(&fixture(include_str!("fixtures/stream_only.json"))),
        ["metadata", RELEASE] => Raw::json(&fixture(include_str!("fixtures/release.json"))),
        ["metadata", ELSEWHERE] => Raw::json(&elsewhere()),
        ["metadata", BAND, "metadata"] => Raw::json(&fixture(include_str!("fixtures/band.json"))),
        ["metadata", ELSEWHERE, "metadata"] => {
            Raw::json(&json!({"result": elsewhere()["metadata"]}))
        }
        ["metadata", _] => Raw::json(&json!({})),
        ["metadata", ..] => Raw::json(&json!({"error": "Couldn't locate item"})),
        // The archive sends whoever asks on to the machine that has it.
        ["download", rest @ ..] => Raw::moved(&format!("/35/items/{}", rest.join("/"))),
        [_, "items", ..] => Raw::new(200, "audio/mpeg", song()),
        ["services", "img", _] => Raw::new(200, "image/jpeg; charset=UTF-8", PICTURE),
        _ => Raw::new(404, "text/html", "<html>Nothing here</html>"),
    }
}

fn elsewhere() -> Value {
    json!({
        "metadata": {
            "identifier": ELSEWHERE, "mediatype": "audio", "title": "A Shellac Record",
            "collection": ["78rpm", "audio_music", "fav-etree"],
        },
        "files": [{"name": "side_a.mp3", "format": "VBR MP3", "title": "Side A"}],
    })
}

/// A search. It asks to be confined before it answers at all.
fn found(url: &Url) -> Raw {
    let get = |name: &str| {
        let mut pairs = url.query_pairs();
        pairs.find(|(key, _)| key == name).map(|(_, v)| v)
    };
    let q = get("q").expect("a query");
    assert!(query::is_confined(&q), "a search that is not confined: {q}");
    let concert = json!({"identifier": CONCERT, "mediatype": "etree", "creator": "Act Casual",
        "title": "Act Casual Live at White Birch Music Festival on 2018-05-12",
        "date": "2018-05-12T00:00:00Z", "year": 2018});
    let older = json!({"identifier": STREAM_ONLY, "mediatype": "etree", "creator": "Grateful Dead",
        "title": "Grateful Dead Live at Frost Amphitheatre - Stanford University on 1987-05-03",
        "date": "1987-05-03T00:00:00Z", "year": 1987});
    let release = json!({"identifier": RELEASE, "mediatype": "audio", "creator": "Nameless Dancers",
        "title": "[45rpm039/2010] Nameless Dancers - Rain Cafe", "year": 2010});
    let band = json!({"identifier": BAND, "mediatype": "collection", "creator": "Act Casual",
        "title": "Act Casual "});
    let docs = if q.starts_with(Part::Bands.confines()) {
        vec![band]
    } else if q.starts_with(Part::Concerts.confines()) {
        vec![concert, older]
    } else if q.starts_with(Part::Releases.confines()) {
        vec![release]
    } else {
        vec![release, concert, older]
    };
    Raw::json(&json!({
        "responseHeader": {"status": 0},
        "response": {"numFound": docs.len(), "start": 0, "docs": docs},
    }))
}

fn album(raw: &str) -> AlbumId {
    format!("archive:{raw}").parse().expect("an id")
}

async fn first_track(provider: &ArchiveProvider, item: &str) -> Track {
    let (_, tracks) = provider.album(&album(item)).await.expect("it opens");
    tracks.into_iter().next().expect("it has a track")
}

async fn stream_of(provider: &ArchiveProvider, track: &TrackId) -> Result<StreamDescriptor> {
    match provider.playback(track, &ResolveOptions::default()).await? {
        Playback::Stream(stream) => Ok(stream),
        Playback::Session(_) => panic!("there is no player of its own"),
    }
}

async fn save(provider: &ArchiveProvider, track: &Track, scratch: &Scratch) -> Result<SavedFile> {
    provider
        .save(track, &scratch.target(), &ResolveOptions::default())
        .await
}

#[tokio::test]
async fn the_provider_conforms() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    for item in [CONCERT, STREAM_ONLY, RELEASE] {
        let known = first_track(&provider, item).await.id;
        check_conformance(&provider, &known).await;
    }
    // It has no library, and says so by listing no part of one.
    assert!(!provider.capabilities().has(Capability::Library));
    assert!(provider.library_sections().is_empty());
}

#[tokio::test]
async fn a_concert_is_an_album_by_its_band() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let (found, tracks) = provider.album(&album(CONCERT)).await.expect("it opens");
    assert_eq!(
        found.title,
        "Act Casual Live at White Birch Music Festival on 2018-05-12"
    );
    assert_eq!(found.year, Some(2018));
    let band = found.artists[0].id.as_ref().expect("the band is linked");
    assert_eq!(band.raw(), BAND);
    let titles: Vec<&str> = tracks.iter().map(|track| track.title.as_str()).collect();
    assert_eq!(titles.len(), 3);
    assert_eq!((titles[0], titles[2]), ("Detroit City", "Shakedown Street"));
    let first = &tracks[0];
    assert_eq!(first.duration, Some(Duration::from_secs(303)));
    assert_eq!(first.artist_line(), "Act Casual");
    assert!(first.id.to_string().starts_with("archive:AC2018-05-12/"));
    assert_eq!(
        first.artwork.0[0].url,
        format!("{}services/img/{CONCERT}", archive.base)
    );
    assert_eq!(
        provider.track(&first.id).await.expect("it is known"),
        *first
    );
}

#[tokio::test]
async fn a_track_plays_the_archives_lasting_address() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let track = first_track(&provider, CONCERT).await;
    archive.take();
    let stream = stream_of(&provider, &track.id).await.expect("it plays");
    assert_eq!(
        stream.url,
        format!("{}download/{CONCERT}/01%20Detroit%20City.mp3", archive.base)
    );
    assert_eq!(stream.codec.as_deref(), Some("mp3"));
    assert_eq!(stream.bitrate_kbps, Some(159));
    assert_eq!(stream.expires_at, None);
    assert_eq!(
        stream.headers.keys().collect::<Vec<_>>(),
        ["User-Agent"],
        "nothing but who asks"
    );
    assert_eq!(archive.take(), Vec::<String>::new(), "it was known already");
}

#[tokio::test]
async fn the_real_archive_is_asked_over_https() {
    let provider = ArchiveProvider::new().expect("a provider");
    assert_eq!(
        provider.artwork(CONCERT).0[0].url,
        "https://archive.org/services/img/AC2018-05-12"
    );
}

#[tokio::test]
async fn nothing_outside_the_two_collections_is_handed_out() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    // The digest is right for the file the item does have.
    let key = "0123456789abcdef";
    let track: TrackId = format!("archive:{ELSEWHERE}/{key}").parse().expect("an id");
    for result in [
        provider.album(&album(ELSEWHERE)).await.map(|_| ()),
        provider.track(&track).await.map(|_| ()),
        stream_of(&provider, &track).await.map(|_| ()),
        provider
            .artist(&format!("archive:{ELSEWHERE}").parse().expect("an id"))
            .await
            .map(|_| ()),
    ] {
        match result {
            Err(ProviderError::NotFound(why)) => assert!(why.contains("only concerts"), "{why}"),
            other => panic!("it was opened: {other:?}"),
        }
    }
    let scratch = Scratch::new();
    let mut whole = first_track(&provider, CONCERT).await;
    whole.id = track;
    assert!(save(&provider, &whole, &scratch).await.is_err());
    assert_eq!(scratch.files(), Vec::<String>::new());
    assert!(
        archive.take().iter().all(|line| !line.contains("download")),
        "no file was asked for"
    );
}

#[tokio::test]
async fn a_made_up_id_asks_nothing() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    for raw in ["../etc", "a/b", "a?b", "-x", "a show"] {
        assert!(provider.album(&album(raw)).await.is_err(), "{raw}");
        let artist = format!("archive:{raw}").parse().expect("an id");
        assert!(provider.artist(&artist).await.is_err(), "{raw}");
        let track = format!("archive:{raw}").parse().expect("an id");
        assert!(stream_of(&provider, &track).await.is_err(), "{raw}");
    }
    assert_eq!(archive.take(), Vec::<String>::new());

    // An item that is there, and a file in it that is not.
    let track = format!("archive:{CONCERT}/0123456789abcdef");
    let track = track.parse().expect("an id");
    assert!(matches!(
        stream_of(&provider, &track).await,
        Err(ProviderError::NotFound(_))
    ));
}

#[tokio::test]
async fn searches_ask_only_for_what_is_wanted() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let query = |text: &str, filter| SearchQuery {
        text: text.into(),
        filter,
    };
    let found = provider
        .search(&query("casual", None))
        .await
        .expect("it answers");
    let titles: Vec<&str> = found.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Bands", "Concerts", "Netlabel releases"]);
    assert_eq!(archive.take().len(), 3);
    for (filter, requests) in [
        (SearchFilter::Artists, 1),
        (SearchFilter::Albums, 2),
        (SearchFilter::Tracks, 0),
        (SearchFilter::Playlists, 0),
        (SearchFilter::Podcasts, 0),
    ] {
        let found = provider.search(&query("casual", Some(filter))).await;
        assert_eq!(
            found.expect("it answers").shelves.len(),
            requests,
            "{filter:?}"
        );
        assert_eq!(archive.take().len(), requests, "{filter:?}");
    }
    let nothing = provider.search(&query(" \"() ", None)).await;
    assert_eq!(nothing.expect("it answers"), SearchResults::default());
    assert_eq!(archive.take(), Vec::<String>::new());
}

#[tokio::test]
async fn home_costs_two_requests() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let page = provider.home().await.expect("it opens");
    let shelves: Vec<(&str, usize)> = page
        .shelves
        .iter()
        .map(|shelf| (shelf.title.as_str(), shelf.items.len()))
        .collect();
    assert_eq!(
        shelves,
        [
            ("Concerts of the week", 2),
            ("Netlabel releases of the week", 1),
            ("New in the Live Music Archive", 2),
            ("New from the netlabels", 1),
        ]
    );
    assert_eq!(archive.take().len(), 2);
}

#[tokio::test]
async fn a_band_has_its_concerts_by_year() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let id: ArtistId = format!("archive:{BAND}").parse().expect("an id");
    let (artist, page) = provider.artist(&id).await.expect("it opens");
    assert_eq!(artist.name, "Act Casual");
    let titles: Vec<&str> = page.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["2018", "1987"]);
    let requests = archive.take();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests
            .iter()
            .filter(|line| line.contains("collection:\"ActCasual\""))
            .count(),
        2
    );
    let nobody: ArtistId = "archive:nobody-at-all".parse().expect("an id");
    assert!(matches!(
        provider.artist(&nobody).await,
        Err(ProviderError::NotFound(_))
    ));
}

#[tokio::test]
async fn the_songs_of_one_recording_are_saved_with_one_request_for_its_cover() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let scratch = Scratch::new();
    let covers = |seen: Vec<String>| {
        seen.iter()
            .filter(|line| line.starts_with("/services/img/"))
            .count()
    };
    let track = first_track(&provider, CONCERT).await;
    archive.take();
    for _ in 0..3 {
        let saved = save(&provider, &track, &scratch).await.expect("saved");
        let cover = saved.cover.expect("it has a cover");
        assert_eq!(std::fs::read(cover).expect("it is there"), PICTURE);
    }
    assert_eq!(covers(archive.take()), 1);
    // Another recording has another, and going back asks again.
    let other = first_track(&provider, RELEASE).await;
    archive.take();
    save(&provider, &other, &scratch).await.expect("saved");
    save(&provider, &track, &scratch).await.expect("saved");
    assert_eq!(covers(archive.take()), 2);
    // One that could not be had is asked for with the next song too.
    archive.set(
        &format!("/services/img/{RELEASE}"),
        Raw::new(500, "text/plain", "no"),
    );
    for _ in 0..2 {
        let saved = save(&provider, &other, &scratch).await.expect("saved");
        assert_eq!(saved.cover, None);
    }
    assert_eq!(covers(archive.take()), 2);
}

#[tokio::test]
async fn a_recording_is_saved_with_its_cover() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let scratch = Scratch::new();
    for item in [CONCERT, RELEASE] {
        let track = first_track(&provider, item).await;
        let saved = save(&provider, &track, &scratch)
            .await
            .expect("it is saved");
        assert!(scratch.target().holds(&saved.audio));
        assert_eq!(std::fs::read(&saved.audio).expect("it is there"), song());
        let cover = saved.cover.expect("it has a cover");
        assert_eq!(std::fs::read(cover).expect("it is there"), PICTURE);
        assert_eq!(scratch.files(), ["abc.cover.jpg", "abc.mp3"]);
    }
}

#[tokio::test]
async fn what_is_for_listening_only_plays_and_is_never_saved() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let scratch = Scratch::new();
    let track = first_track(&provider, STREAM_ONLY).await;
    let stream = stream_of(&provider, &track.id).await.expect("it plays");
    assert!(stream.url.ends_with("/gd1987-05-03d1t01.mp3"));
    archive.take();
    match save(&provider, &track, &scratch).await {
        Err(ProviderError::NotForSaving(why)) => assert!(why.contains("listening only"), "{why}"),
        other => panic!("it was saved: {other:?}"),
    }
    assert_eq!(archive.take(), Vec::<String>::new(), "nothing was fetched");
    assert_eq!(scratch.files(), Vec::<String>::new());
}

#[tokio::test]
async fn a_save_that_fails_leaves_nothing() {
    let archive = Archive::start().await;
    let mut provider = archive.provider();
    provider.limits = Limits {
        stall: Duration::from_millis(300),
        whole: Duration::from_secs(20),
        most: 1_000_000,
    };
    let track = first_track(&provider, CONCERT).await;
    let place = format!("/35/items/{CONCERT}/01%20Detroit%20City.mp3");
    let scratch = Scratch::new();
    let whole = song();
    let sound = |body: Vec<u8>| Raw::new(200, "audio/mpeg", body);
    let cut_short = Raw {
        length: Some(whole.len()),
        ..sound(whole[..300_000].to_vec())
    };
    let hanging = Raw {
        hangs: true,
        ..cut_short.clone()
    };
    for (what, raw) in [
        ("a page", Raw::new(200, "text/html", "<html>Busy</html>")),
        (
            "a page that says it is sound",
            sound(b"\n<!DOCTYPE html>".to_vec()),
        ),
        ("nothing", sound(Vec::new())),
        ("half of it", cut_short),
        ("half of it and no end", hanging),
        ("too much", sound(vec![7; 1_000_001])),
        ("a part", Raw::new(206, "audio/mpeg", whole.clone())),
        ("a refusal", Raw::new(403, "text/html", "")),
        ("another host", Raw::moved("https://example.org/a.mp3")),
    ] {
        archive.set(&place, raw);
        let saved = save(&provider, &track, &scratch).await;
        assert!(saved.is_err(), "{what} was saved: {saved:?}");
        assert_eq!(scratch.files(), Vec::<String>::new(), "{what}");
    }

    // Given up in the middle.
    provider.limits.stall = Duration::from_secs(20);
    archive.set(
        &place,
        Raw {
            hangs: true,
            length: Some(whole.len()),
            ..sound(whole[..400_000].to_vec())
        },
    );
    let given_up = tokio::time::timeout(
        Duration::from_millis(500),
        save(&provider, &track, &scratch),
    )
    .await;
    assert!(given_up.is_err());
    assert_eq!(scratch.files(), Vec::<String>::new());

    // A limit on the whole of it, whatever still trickles in.
    provider.limits.whole = Duration::from_millis(300);
    assert!(matches!(
        save(&provider, &track, &scratch).await,
        Err(ProviderError::Network(_))
    ));
    assert_eq!(scratch.files(), Vec::<String>::new());
}

#[tokio::test]
async fn a_cover_that_is_no_picture_is_done_without() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let scratch = Scratch::new();
    let track = first_track(&provider, CONCERT).await;
    let place = format!("/services/img/{CONCERT}");
    archive.set(&place, Raw::new(200, "image/jpeg", "<svg/>"));
    let saved = save(&provider, &track, &scratch)
        .await
        .expect("it is saved");
    assert_eq!(saved.cover, None);
    assert_eq!(scratch.files(), ["abc.mp3"]);
}

#[tokio::test]
async fn a_wish_to_be_left_alone_is_kept() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let mut busy = Raw::new(429, "text/html", "");
    busy.headers.push_str("Retry-After: 120\r\n");
    archive.set("/advancedsearch.php", busy);
    assert_eq!(provider.home().await, Err(ProviderError::RateLimited));
    let asked = archive.take().len();
    assert!(asked <= 2);
    assert_eq!(
        provider.album(&album(CONCERT)).await,
        Err(ProviderError::RateLimited)
    );
    assert_eq!(archive.take(), Vec::<String>::new(), "it is left alone");
}

#[tokio::test]
async fn a_reply_that_is_wrong_is_an_error_in_words() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    let place = format!("/metadata/{CONCERT}");
    let too_long = vec![b' '; http::MOST_READ + 1];
    for (raw, transient) in [
        (Raw::new(200, "application/json", "{"), false),
        (Raw::new(200, "text/html", "<html>Down</html>"), false),
        (Raw::new(200, "application/json", too_long), false),
        (Raw::moved("https://example.org/metadata/x"), false),
        (Raw::moved(&place), false),
        (Raw::new(503, "text/html", "secret words"), true),
    ] {
        archive.set(&place, raw);
        let error = provider
            .album(&album(CONCERT))
            .await
            .expect_err("it cannot be read");
        assert_eq!(error.is_transient(), transient, "{error}");
        assert!(!error.to_string().contains("secret"), "{error}");
    }
    // Nothing of that was kept.
    archive.set(
        &place,
        Raw::json(&fixture(include_str!("fixtures/concert.json"))),
    );
    assert!(provider.album(&album(CONCERT)).await.is_ok());
}

#[tokio::test]
async fn only_so_many_descriptions_are_kept() {
    let archive = Archive::start().await;
    let provider = archive.provider();
    for number in 0..MOST_KEPT + 3 {
        let name = format!("show-{number}");
        let mut item = fixture(include_str!("fixtures/concert.json"));
        item["metadata"]["identifier"] = json!(name);
        archive.set(&format!("/metadata/{name}"), Raw::json(&item));
        provider.album(&album(&name)).await.expect("it opens");
    }
    assert_eq!(provider.kept().len(), MOST_KEPT);
}

#[test]
fn links_open_an_items_page() {
    let provider = ArchiveProvider::new().expect("a provider");
    for (link, item) in [
        ("https://archive.org/details/AC2018-05-12", Some(CONCERT)),
        (
            "http://www.archive.org/details/AC2018-05-12?sort=x#y",
            Some(CONCERT),
        ),
        (
            "https://archive.org/details/AC2018-05-12/01+Detroit+City.wav",
            Some(CONCERT),
        ),
        ("https://archive.org/details/@someone", None),
        ("https://archive.org/details/", None),
        ("https://archive.org/download/AC2018-05-12", None),
        ("https://archive.org.example/details/AC2018-05-12", None),
        ("https://web.archive.org/details/AC2018-05-12", None),
        ("https://archive.org/details/a%2F..%2Fb", None),
        ("file:///details/AC2018-05-12", None),
        ("nonsense", None),
    ] {
        let wanted = item.map(|item| LinkTarget::Album(album(item)));
        assert_eq!(provider.link_target(link), wanted, "{link}");
    }
    let track = format!("archive:{CONCERT}/0123456789abcdef");
    assert_eq!(
        provider
            .track_url(&track.parse().expect("an id"))
            .as_deref(),
        Some("https://archive.org/details/AC2018-05-12")
    );
    for other in [
        "ytmusic:abc",
        "archive:abc",
        "archive:../x/0123456789abcdef",
    ] {
        assert_eq!(provider.track_url(&other.parse().expect("an id")), None);
    }
}
