// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provider against a stand-in for the directory on this computer,
//! which answers the directory's paths with trimmed recordings of its
//! replies (26 December 2026). No test asks the directory itself.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use azmusic_provider::testkit::check_conformance;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// The first station of the recorded search, and one of the recorded
/// top lists.
const SMOOTH: &str = "d28420a4-eccf-47a2-ace1-088c7e7cb7e0";
const SWISS: &str = "766a0b33-3936-458b-ab92-db8500dccaf9";
/// A station nobody lists.
const NOBODYS: &str = "00000000-0000-4000-8000-000000000000";

/// A folder of a test's own, gone when the test is.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-radio-{}-{made}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).expect("a scratch folder");
        Self(path)
    }

    /// Where the stations are kept: a folder that is not there yet.
    fn folder(&self) -> PathBuf {
        self.0.join("radio")
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.folder())
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One request the stand-in got.
#[derive(Debug, Clone)]
struct Seen {
    path: String,
    query: Vec<(String, String)>,
    agent: String,
}

impl Seen {
    fn value(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// How the stand-in answers.
#[derive(Default)]
struct World {
    seen: Vec<Seen>,
    /// A status it answers everything with; 0 for no answer at all.
    status: Option<u16>,
    /// A body it answers everything with.
    body: Option<Vec<u8>>,
    /// Whether it says how long its answer is.
    unsized_answers: bool,
    /// Stations it no longer lists by id.
    gone: Vec<String>,
    /// A station and where it sends from now.
    moved: Option<(String, String)>,
    /// What a search finds, in place of the recording.
    found: Option<Value>,
}

struct Server {
    address: String,
    at: SocketAddr,
    world: Arc<Mutex<World>>,
}

fn recorded(name: &str) -> Value {
    let text = match name {
        "search" => include_str!("fixtures/stations_search.json"),
        "top" => include_str!("fixtures/stations_top.json"),
        "tags" => include_str!("fixtures/tags.json"),
        "countries" => include_str!("fixtures/countries.json"),
        other => panic!("no recording called {other}"),
    };
    serde_json::from_str(text).expect("a recording is JSON")
}

impl Server {
    async fn start() -> Self {
        Self::start_at("127.0.0.1:0").await.expect("a port")
    }

    async fn start_at(at: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(at).await?;
        let at = listener.local_addr()?;
        let world = Arc::new(Mutex::new(World::default()));
        let served = world.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let world = served.clone();
                tokio::spawn(async move {
                    let _ = serve(stream, &world).await;
                });
            }
        });
        Ok(Self {
            address: format!("http://{at}"),
            at,
            world,
        })
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().expect("no test panicked holding it")
    }

    /// The requests since this was last asked.
    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut self.world().seen)
    }

    /// The paths of those requests.
    fn paths(&self) -> Vec<String> {
        self.take().into_iter().map(|seen| seen.path).collect()
    }

    fn provider(&self, scratch: &Scratch) -> RadioProvider {
        RadioProvider::with_directory(&self.address, scratch.folder()).expect("a stand-in")
    }
}

async fn serve(mut stream: TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut buffer = [0_u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        head.extend_from_slice(&buffer[..read]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let agent = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("user-agent")
                .then(|| value.trim().to_owned())
        })
        .unwrap_or_default();
    let url = url::Url::parse(&format!("http://stand-in{target}")).expect("a target");
    let seen = Seen {
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        agent,
    };
    let (status, body, unsized_answers) = {
        let mut world = world.lock().expect("no test panicked holding it");
        world.seen.push(seen.clone());
        let (status, body) = answer(&world, &seen);
        (
            world.status.unwrap_or(status),
            world.body.clone().unwrap_or(body),
            world.unsized_answers,
        )
    };
    if status == 0 {
        std::future::pending::<()>().await;
    }
    let length = if unsized_answers {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", body.len())
    };
    let head = format!(
        "HTTP/1.1 {status} Whatever\r\nContent-Type: application/json\r\n{length}Connection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

fn answer(world: &World, seen: &Seen) -> (u16, Vec<u8>) {
    let parts: Vec<&str> = seen.path.split('/').skip(1).collect();
    let every = || {
        let mut rows = recorded("search").as_array().expect("a list").clone();
        rows.extend(recorded("top").as_array().expect("a list").clone());
        rows
    };
    let reply = match parts.as_slice() {
        ["json", "stations", "search"] => world.found.clone().unwrap_or_else(|| recorded("search")),
        ["json", "stations", "topvote" | "topclick" | "lastclick", _] => recorded("top"),
        ["json", "stations", "byuuid"] => {
            let wanted = seen.value("uuids").unwrap_or_default();
            let mut rows: Vec<Value> = every()
                .into_iter()
                .filter(|row| row["stationuuid"] == wanted)
                .filter(|_| !world.gone.iter().any(|gone| gone == wanted))
                .collect();
            if let Some((uuid, stream)) = &world.moved
                && uuid == wanted
            {
                for row in &mut rows {
                    row["url_resolved"] = json!(stream);
                }
            }
            json!(rows)
        }
        ["json", "tags"] => recorded("tags"),
        ["json", "countries"] => recorded("countries"),
        ["json", "url", uuid] => json!({
            "ok": true,
            "message": "retrieved station url",
            "stationuuid": uuid,
            "name": "Whatever",
            "url": "http://stream.example/live",
        }),
        _ => return (404, b"Nothing here".to_vec()),
    };
    (200, reply.to_string().into_bytes())
}

fn track(uuid: &str) -> TrackId {
    TrackId::new(ProviderId::new("radio").expect("a valid id"), uuid).expect("a valid id")
}

async fn stream_of(provider: &RadioProvider, uuid: &str) -> Result<StreamDescriptor> {
    match provider
        .playback(&track(uuid), &ResolveOptions::default())
        .await?
    {
        Playback::Stream(stream) => Ok(stream),
        Playback::Session(_) => panic!("a station plays in the engine"),
    }
}

fn titles(items: &[Item]) -> Vec<&str> {
    items
        .iter()
        .filter_map(Item::track)
        .map(|track| track.title.as_str())
        .collect()
}

fn shelves(page: &Page) -> Vec<&str> {
    page.shelves
        .iter()
        .map(|shelf| shelf.title.as_str())
        .collect()
}

#[tokio::test]
async fn it_keeps_the_rules_every_provider_keeps() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    assert_eq!(provider.id().as_str(), "radio");
    assert_eq!(provider.display_name(), "Internet radio");
    check_conformance(&provider, &track(SMOOTH)).await;

    // Every request said who asked, as the directory wants of a client.
    let seen = server.take();
    assert!(!seen.is_empty());
    for request in &seen {
        assert_eq!(
            request.agent,
            concat!("azmusic/", env!("CARGO_PKG_VERSION")),
            "{}",
            request.path
        );
        assert!(request.path.starts_with("/json/"), "{}", request.path);
    }
}

#[tokio::test]
async fn nobody_signs_in_and_only_what_works_is_said() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let can = provider.capabilities();
    for capability in [
        Capability::Home,
        Capability::Explore,
        Capability::Moods,
        Capability::Search,
        Capability::TrackInfo,
        Capability::Library,
        Capability::Rating,
        Capability::PlayReporting,
    ] {
        assert!(can.has(capability), "{capability:?}");
    }
    for capability in [
        Capability::Auth,
        Capability::Catalog,
        Capability::Radio,
        Capability::Saving,
        Capability::OwnPlayer,
        Capability::History,
        Capability::Lyrics,
        Capability::SearchSuggestions,
        Capability::PlaylistEditing,
    ] {
        assert!(!can.has(capability), "{capability:?}");
    }
    assert!(provider.sign_in_methods().is_empty());
    assert!(provider.notice().is_none());
    assert!(provider.track_url(&track(SMOOTH)).is_none());
    // The kept stations are one part of the library, shown once, and a
    // category is a genre or a country.
    assert_eq!(provider.library_sections(), [LibrarySection::Liked]);
    assert_eq!(
        provider.categories_name().as_deref(),
        Some("Genres & countries")
    );
    // Making one asked nothing and wrote nothing.
    assert!(server.take().is_empty());
    assert!(!scratch.folder().exists());
}

#[tokio::test]
async fn a_search_finds_stations_by_name() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);

    let found = provider
        .search(&SearchQuery::new("  smooth \n jazz "))
        .await
        .expect("a search");
    assert!(found.top.is_none());
    assert_eq!(found.shelves.len(), 1);
    assert_eq!(
        titles(&found.shelves[0].items),
        [
            "101 SMOOTH JAZZ",
            "Smooth Jazz Lounge",
            "Radio Swiss Jazz (AAC 192)"
        ]
    );
    let first = found.tracks().next().expect("a station");
    assert_eq!(first.id, track(SMOOTH));
    assert_eq!(first.duration, None);
    assert_eq!(
        first.artists[0].name,
        "The United States Of America · easy listening, jazz · MP3 192 kbps"
    );
    assert_eq!(first.like, LikeStatus::Indifferent);

    let seen = server.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/json/stations/search");
    assert_eq!(seen[0].value("name"), Some("smooth jazz"));
    assert_eq!(seen[0].value("hidebroken"), Some("true"));
    assert_eq!(seen[0].value("order"), Some("clickcount"));
    assert_eq!(seen[0].value("reverse"), Some("true"));
    assert_eq!(seen[0].value("limit"), Some("100"));
}

#[tokio::test]
async fn what_is_typed_stays_one_value_of_the_request() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let typed = "a&limit=9999&b=c d/é#?%00+";
    provider
        .search(&SearchQuery::new(typed))
        .await
        .expect("a search");
    let seen = server.take();
    assert_eq!(seen[0].path, "/json/stations/search");
    assert_eq!(seen[0].value("name"), Some(typed));
    assert_eq!(seen[0].value("limit"), Some("100"));
    assert_eq!(seen[0].query.len(), 5);

    // No more is sent than a name is long.
    provider
        .search(&SearchQuery::new("x".repeat(5000)))
        .await
        .expect("a search");
    let seen = server.take();
    assert_eq!(seen[0].value("name").map(str::len), Some(SEARCH_LIMIT));
}

#[tokio::test]
async fn a_search_for_nothing_or_for_what_radio_has_not_asks_nobody() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    for text in ["", "   ", "\n\t", "\u{202e}"] {
        let found = provider.search(&SearchQuery::new(text)).await;
        assert_eq!(found.expect("an answer"), SearchResults::default());
    }
    for filter in [
        SearchFilter::Albums,
        SearchFilter::Artists,
        SearchFilter::Playlists,
        SearchFilter::Podcasts,
        SearchFilter::Episodes,
    ] {
        let query = SearchQuery {
            text: "jazz".into(),
            filter: Some(filter),
        };
        let found = provider.search(&query).await.expect("an answer");
        assert_eq!(found, SearchResults::default(), "{filter:?}");
    }
    assert!(server.take().is_empty());

    let query = SearchQuery {
        text: "jazz".into(),
        filter: Some(SearchFilter::Tracks),
    };
    assert_eq!(
        provider
            .search(&query)
            .await
            .expect("stations")
            .tracks()
            .count(),
        3
    );
}

#[tokio::test]
async fn the_first_page_has_what_is_listened_to_and_voted_for() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let page = provider.home().await.expect("a page");
    assert_eq!(page.title, "Internet radio");
    assert_eq!(shelves(&page), ["Most listened to", "Most voted for"]);
    assert_eq!(
        titles(&page.shelves[0].items),
        ["Radio Armisa", "Anon.FM", "Classic Vinyl HD"]
    );
    let mut paths = server.paths();
    paths.sort();
    assert_eq!(
        paths,
        ["/json/stations/topclick/24", "/json/stations/topvote/24"]
    );
}

#[tokio::test]
async fn the_page_to_explore_has_what_was_started_a_moment_ago() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let page = provider.explore().await.expect("a page");
    assert_eq!(shelves(&page), ["Listened to just now"]);
    assert_eq!(page.shelves[0].items.len(), 3);
    let seen = server.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/json/stations/lastclick/24");
    assert_eq!(seen[0].value("hidebroken"), Some("true"));

    server.world().status = Some(503);
    assert!(matches!(
        provider.explore().await,
        Err(ProviderError::Network(_))
    ));
}

#[tokio::test]
async fn the_first_page_has_the_users_country_and_the_stations_kept() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let directory = Directory::on_this_computer(&server.address).expect("a stand-in");
    let provider = RadioProvider::of(directory, scratch.folder(), Some("CH".into()));
    provider
        .rate(&track(SWISS), LikeStatus::Liked)
        .await
        .expect("kept");
    server.take();

    let page = provider.home().await.expect("a page");
    assert_eq!(
        shelves(&page),
        [
            "Your stations",
            // Named as the directory names it, from its own stations.
            "Popular in The United States Of America",
            "Most listened to",
            "Most voted for"
        ]
    );
    assert_eq!(
        titles(&page.shelves[0].items),
        ["Radio Swiss Jazz (AAC 192)"]
    );
    // The kept one is marked wherever it is listed.
    let liked: Vec<LikeStatus> = page.shelves[1]
        .items
        .iter()
        .filter_map(Item::track)
        .map(|track| track.like)
        .collect();
    assert_eq!(
        liked,
        [
            LikeStatus::Indifferent,
            LikeStatus::Indifferent,
            LikeStatus::Liked
        ]
    );
    let seen = server.take();
    let country = seen
        .iter()
        .find(|request| request.path == "/json/stations/search")
        .expect("the country was asked for");
    assert_eq!(country.value("countrycode"), Some("CH"));
    assert_eq!(country.value("limit"), Some("24"));
    assert_eq!(country.value("name"), None);
}

#[tokio::test]
async fn with_the_directory_out_of_order_the_kept_stations_are_the_page() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    server.world().status = Some(503);
    let error = provider.home().await.expect_err("nothing to show");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    assert!(matches!(
        provider.moods().await,
        Err(ProviderError::Network(_))
    ));
    assert!(matches!(
        provider.search(&SearchQuery::new("jazz")).await,
        Err(ProviderError::Network(_))
    ));

    server.world().status = None;
    provider
        .rate(&track(SMOOTH), LikeStatus::Liked)
        .await
        .expect("kept");
    server.world().status = Some(503);
    let page = provider.home().await.expect("the kept stations");
    assert_eq!(shelves(&page), ["Your stations"]);
}

#[tokio::test]
async fn genres_and_countries_open_to_their_stations() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let page = provider.moods().await.expect("a page");
    assert_eq!(shelves(&page), ["Genres", "Countries"]);
    let Item::Category(pop) = &page.shelves[0].items[0] else {
        panic!("a genre");
    };
    assert_eq!((pop.id.raw(), pop.title.as_str()), ("tag:pop", "Pop"));
    let Item::Category(germany) = &page.shelves[1].items[1] else {
        panic!("a country");
    };
    assert_eq!(
        (germany.id.raw(), germany.title.as_str()),
        ("country:DE", "Germany")
    );
    let seen = server.take();
    let tags = seen
        .iter()
        .find(|request| request.path == "/json/tags")
        .expect("the tags were asked for");
    assert_eq!(tags.value("order"), Some("stationcount"));
    assert_eq!(tags.value("limit"), Some("60"));
    assert!(seen.iter().any(|request| request.path == "/json/countries"));

    let genre = provider.category(&pop.id).await.expect("a genre's page");
    assert_eq!(genre.title, "Pop");
    assert_eq!(shelves(&genre), ["Stations"]);
    let seen = server.take();
    assert_eq!(seen[0].path, "/json/stations/search");
    assert_eq!(seen[0].value("tag"), Some("pop"));
    assert_eq!(seen[0].value("tagExact"), Some("true"));
    assert_eq!(seen[0].value("countrycode"), None);

    let country = provider
        .category(&germany.id)
        .await
        .expect("a country's page");
    // The stand-in answers every search alike: the name is the
    // directory's, from the first station.
    assert_eq!(country.title, "The United States Of America");
    let seen = server.take();
    assert_eq!(seen[0].value("countrycode"), Some("DE"));
    assert_eq!(seen[0].value("tag"), None);

    // A country with no station is a page with its letters for a name.
    server.world().found = Some(json!([]));
    let empty = provider.category(&germany.id).await.expect("a page");
    assert_eq!((empty.title.as_str(), empty.shelves.len()), ("DE", 0));
}

#[tokio::test]
async fn a_genre_or_country_nobody_listed_is_asked_of_nobody() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let radio = ProviderId::new("radio").expect("a valid id");
    for raw in [
        "anything",
        "tag:",
        "tag:two\nlines",
        "country:de",
        "country:DEU",
        "country:../..",
        "state:DE",
    ] {
        let id = CategoryId::new(radio.clone(), raw).expect("an id");
        let answer = provider.category(&id).await;
        assert!(
            matches!(answer, Err(ProviderError::NotFound(_))),
            "{raw:?}: {answer:?}"
        );
    }
    assert!(server.take().is_empty());
}

#[tokio::test]
async fn a_station_plays_as_a_broadcast_from_where_the_directory_found_it() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);

    // One nobody listed yet is asked for by its id.
    let stream = stream_of(&provider, SMOOTH).await.expect("it plays");
    assert!(stream.live);
    assert_eq!(stream.url, "http://jking.cdnstream1.com/b22139_128mp3");
    assert_eq!(stream.duration, None);
    assert_eq!(stream.expires_at, None);
    assert!(stream.headers.is_empty());
    assert!(stream.pieces.is_none());
    assert_eq!(stream.codec.as_deref(), Some("MP3"));
    assert_eq!(stream.bitrate_kbps, Some(192));
    let seen = server.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/json/stations/byuuid");
    assert_eq!(seen[0].value("uuids"), Some(SMOOTH));

    // And one a list just held is asked about no more: neither to play
    // it nor to look it up.
    stream_of(&provider, SMOOTH).await.expect("it plays");
    provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect("a search");
    server.take();
    let stream = stream_of(&provider, SWISS).await.expect("it plays");
    assert_eq!(stream.url, "https://stream.srg-ssr.ch/srgssr/rsj/aac/192");
    let looked_up = provider.track(&track(SWISS)).await.expect("a station");
    assert_eq!(looked_up.title, "Radio Swiss Jazz (AAC 192)");
    assert!(server.take().is_empty());
    // Playing told the directory nothing: that is the core's to ask for.
}

#[tokio::test]
async fn what_is_no_station_of_the_directory_is_not_found() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);

    let error = stream_of(&provider, NOBODYS).await.expect_err("no station");
    assert!(matches!(error, ProviderError::NotFound(_)), "{error:?}");
    assert_eq!(server.paths(), ["/json/stations/byuuid"]);

    // What is not an id of the directory's is never sent to it.
    let radio = ProviderId::new("radio").expect("a valid id");
    let other = ProviderId::new("someone-else").expect("a valid id");
    let odd = [
        TrackId::new(other, SMOOTH).expect("an id"),
        TrackId::new(radio.clone(), "../../etc/passwd").expect("an id"),
        TrackId::new(radio.clone(), SMOOTH.to_uppercase()).expect("an id"),
        TrackId::new(radio.clone(), format!("{SMOOTH}?x=1")).expect("an id"),
        TrackId::new(radio, "http://127.0.0.1/").expect("an id"),
    ];
    for id in &odd {
        let options = ResolveOptions::default();
        assert!(
            matches!(
                provider.playback(id, &options).await,
                Err(ProviderError::NotFound(_))
            ),
            "{id}"
        );
        assert!(matches!(
            provider.track(id).await,
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            provider.rate(id, LikeStatus::Liked).await,
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            provider.rate(id, LikeStatus::Indifferent).await,
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            provider.report_played(id).await,
            Err(ProviderError::NotFound(_))
        ));
    }
    assert!(server.take().is_empty());
    assert!(!scratch.folder().exists());
}

#[tokio::test]
async fn the_directory_is_told_when_a_station_is_started() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    provider
        .report_played(&track(SMOOTH))
        .await
        .expect("it was told");
    assert_eq!(server.paths(), [format!("/json/url/{SMOOTH}")]);

    server.world().status = Some(500);
    let error = provider
        .report_played(&track(SMOOTH))
        .await
        .expect_err("it is out of order");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
}

#[tokio::test]
async fn a_liked_station_is_kept_in_a_file_and_listed() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    assert!(
        provider
            .library(LibrarySection::Liked)
            .await
            .expect("a list")
            .is_empty()
    );
    assert!(!scratch.folder().exists(), "looking makes no folder");

    provider
        .rate(&track(SMOOTH), LikeStatus::Liked)
        .await
        .expect("kept");
    provider
        .rate(&track(SWISS), LikeStatus::Liked)
        .await
        .expect("kept");
    // Twice is once.
    provider
        .rate(&track(SMOOTH), LikeStatus::Liked)
        .await
        .expect("kept already");
    assert_eq!(
        scratch.files(),
        ["stations.json"],
        "and nothing half-written"
    );
    let written: Value = serde_json::from_slice(
        &std::fs::read(scratch.folder().join("stations.json")).expect("the file"),
    )
    .expect("JSON");
    assert_eq!(written["version"], 1);
    assert_eq!(written["stations"].as_array().map(Vec::len), Some(2));

    for section in [LibrarySection::Liked, LibrarySection::Tracks] {
        let kept = provider.library(section).await.expect("a list");
        // The one kept last is first.
        assert_eq!(
            titles(&kept),
            ["Radio Swiss Jazz (AAC 192)", "101 SMOOTH JAZZ"]
        );
        assert!(
            kept.iter()
                .filter_map(Item::track)
                .all(|track| track.like == LikeStatus::Liked)
        );
    }
    for section in [
        LibrarySection::Playlists,
        LibrarySection::Albums,
        LibrarySection::Artists,
    ] {
        assert!(provider.library(section).await.expect("a list").is_empty());
    }
    assert!(matches!(
        provider.library(LibrarySection::History).await,
        Err(ProviderError::Unsupported(Capability::History))
    ));
    assert_eq!(
        provider.track(&track(SMOOTH)).await.expect("it").like,
        LikeStatus::Liked
    );

    // Another run finds them, having asked the directory nothing.
    server.take();
    let later = server.provider(&scratch);
    let kept = later.library(LibrarySection::Liked).await.expect("a list");
    assert_eq!(kept.len(), 2);
    assert!(server.take().is_empty());

    // Taken back, and disliked, a station is let go of.
    later
        .rate(&track(SMOOTH), LikeStatus::Indifferent)
        .await
        .expect("let go of");
    later
        .rate(&track(SWISS), LikeStatus::Disliked)
        .await
        .expect("let go of");
    later
        .rate(&track(NOBODYS), LikeStatus::Indifferent)
        .await
        .expect("nothing to do");
    assert!(
        later
            .library(LibrarySection::Liked)
            .await
            .expect("a list")
            .is_empty()
    );
    assert_eq!(scratch.files(), ["stations.json"]);
    assert!(server.take().is_empty(), "letting go asks nobody");
}

#[tokio::test]
async fn a_kept_station_plays_with_the_directory_out_of_reach_and_follows_it_when_it_moves() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    server
        .provider(&scratch)
        .rate(&track(SMOOTH), LikeStatus::Liked)
        .await
        .expect("kept");

    // Out of order: from the file.
    server.world().status = Some(503);
    let provider = server.provider(&scratch);
    let stream = stream_of(&provider, SMOOTH).await.expect("it plays");
    assert_eq!(stream.url, "http://jking.cdnstream1.com/b22139_128mp3");
    // One that is not kept has nowhere to come from.
    let error = stream_of(&provider, SWISS).await.expect_err("not kept");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");

    // No longer listed: from the file still.
    server.world().status = None;
    server.world().gone = vec![SMOOTH.into()];
    let provider = server.provider(&scratch);
    let stream = stream_of(&provider, SMOOTH).await.expect("it plays");
    assert_eq!(stream.url, "http://jking.cdnstream1.com/b22139_128mp3");

    // Moved: where the directory says now, and the file follows.
    server.world().gone.clear();
    server.world().moved = Some((SMOOTH.into(), "https://new.example/live".into()));
    let provider = server.provider(&scratch);
    let stream = stream_of(&provider, SMOOTH).await.expect("it plays");
    assert_eq!(stream.url, "https://new.example/live");
    server.world().status = Some(503);
    let provider = server.provider(&scratch);
    let stream = stream_of(&provider, SMOOTH).await.expect("it plays");
    assert_eq!(stream.url, "https://new.example/live");
}

/// Two of azmusic open on one folder, as with `--new-instance`.
#[tokio::test]
async fn a_station_kept_in_another_window_is_not_lost() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let (one, other) = (server.provider(&scratch), server.provider(&scratch));
    let liked = async |provider: &RadioProvider| {
        let kept = provider.library(LibrarySection::Liked).await;
        kept.expect("a list").len()
    };
    assert_eq!(liked(&one).await, 0);
    let keep = LikeStatus::Liked;
    other.rate(&track(SWISS), keep).await.expect("kept");
    one.rate(&track(SMOOTH), keep).await.expect("kept");
    assert_eq!(liked(&server.provider(&scratch)).await, 2);

    let let_go = LikeStatus::Indifferent;
    other.rate(&track(SWISS), let_go).await.expect("let go of");
    assert_eq!(liked(&server.provider(&scratch)).await, 1);
}

fn write_kept(scratch: &Scratch, text: &str) -> PathBuf {
    std::fs::create_dir_all(scratch.folder()).expect("the folder");
    let file = scratch.folder().join("stations.json");
    std::fs::write(&file, text).expect("the file");
    file
}

#[tokio::test]
async fn a_file_of_kept_stations_is_believed_no_more_than_the_directory() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let station = |uuid: &str, name: &str, stream: &str, picture: &str| json!({"uuid": uuid, "name": name, "stream": stream, "picture": picture});
    let text = json!({
        "version": 1,
        "stations": [
            station(SMOOTH, "Fine\nFM \u{202e}", "http://stream.example/live", "file:///home/me/a.png"),
            station(SWISS, "A file", "file:///etc/passwd", ""),
            station(NOBODYS, "A program", "edl://!new_stream;/etc/passwd", ""),
            station("../../x", "No id", "http://stream.example/live", ""),
            station(SMOOTH, "Twice", "http://stream.example/live", ""),
            {"uuid": 7},
            "a station",
        ],
    });
    write_kept(&scratch, &text.to_string());
    let provider = server.provider(&scratch);
    let kept = provider
        .library(LibrarySection::Liked)
        .await
        .expect("a list");
    assert_eq!(titles(&kept), ["Fine FM"]);
    let only = kept[0].track().expect("a station");
    assert!(only.artwork.0.is_empty());

    // With the directory out of reach the kept address is all there is,
    // and the ones that were dropped play nothing.
    server.world().status = Some(503);
    for dropped in [SWISS, NOBODYS] {
        assert!(stream_of(&provider, dropped).await.is_err());
    }
    assert_eq!(
        stream_of(&provider, SMOOTH).await.expect("it plays").url,
        "http://stream.example/live"
    );
}

#[tokio::test]
async fn a_file_that_is_no_list_is_set_aside_and_never_written_over() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    write_kept(&scratch, "not a list at all {");
    let provider = server.provider(&scratch);
    assert!(
        provider
            .library(LibrarySection::Liked)
            .await
            .expect("a list")
            .is_empty()
    );
    assert_eq!(
        scratch.files(),
        ["stations.json"],
        "reading changes nothing"
    );
    provider
        .rate(&track(SMOOTH), LikeStatus::Liked)
        .await
        .expect("kept");
    assert_eq!(
        scratch.files(),
        ["stations.json", "stations.json.unreadable"]
    );
    assert_eq!(
        std::fs::read_to_string(scratch.folder().join("stations.json.unreadable")).expect("it"),
        "not a list at all {"
    );
    assert_eq!(
        provider
            .library(LibrarySection::Liked)
            .await
            .expect("a list")
            .len(),
        1
    );

    // What cannot be read at all is left alone, and nothing is kept in
    // its place.
    let other = Scratch::new();
    std::fs::create_dir_all(other.folder().join("stations.json")).expect("a folder in its place");
    let provider = server.provider(&other);
    assert!(matches!(
        provider.library(LibrarySection::Liked).await,
        Err(ProviderError::Other(_))
    ));
    assert!(matches!(
        provider.rate(&track(SMOOTH), LikeStatus::Liked).await,
        Err(ProviderError::Other(_))
    ));
    assert!(other.folder().join("stations.json").is_dir());
    // The rows are listed all the same, with none marked.
    assert_eq!(
        provider
            .search(&SearchQuery::new("jazz"))
            .await
            .expect("stations")
            .tracks()
            .count(),
        3
    );
}

#[tokio::test]
async fn no_more_is_read_of_an_answer_than_a_list_is_long() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let mut long = b"[".to_vec();
    long.resize(5 * 1024 * 1024, b' ');
    long.push(b']');
    server.world().body = Some(long);
    for unsized_answers in [false, true] {
        server.world().unsized_answers = unsized_answers;
        let error = provider
            .search(&SearchQuery::new("jazz"))
            .await
            .expect_err("too long");
        assert!(matches!(error, ProviderError::Incompatible(_)), "{error:?}");
    }

    // What is no JSON, or no list, is no stations.
    server.world().body = Some(b"<html>Come back later</html>".to_vec());
    let error = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect_err("no JSON");
    assert!(matches!(error, ProviderError::Incompatible(_)), "{error:?}");
    server.world().body = Some(br#"{"error":"no"}"#.to_vec());
    let found = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect("an answer");
    assert_eq!(found, SearchResults::default());
}

#[tokio::test]
async fn a_directory_that_does_not_answer_is_given_up_in_time() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    server.world().status = Some(0);
    let began = Instant::now();
    let error = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect_err("no answer");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn no_error_repeats_what_was_searched_for_or_where() {
    let server = Server::start().await;
    let scratch = Scratch::new();
    let provider = server.provider(&scratch);
    let typed = "a-very-private-search";
    let port = server.at.port().to_string();
    for (status, body) in [
        (Some(500), None),
        (Some(404), None),
        (Some(429), None),
        (Some(302), None),
        (None, Some(b"oops".to_vec())),
    ] {
        server.world().status = status;
        server.world().body = body;
        let error = provider
            .search(&SearchQuery::new(typed))
            .await
            .expect_err("it failed");
        let said = format!("{error} {error:?}");
        assert!(!said.contains(typed), "{said}");
        assert!(!said.contains(&port), "{said}");
        assert!(!said.contains("127.0.0.1"), "{said}");
    }
    // A dead port too, whose error is the library's own.
    drop(server);
    let nowhere = RadioProvider::with_directory("http://127.0.0.1:9", scratch.folder())
        .expect("a stand-in that is not there");
    let error = nowhere
        .search(&SearchQuery::new(typed))
        .await
        .expect_err("nobody there");
    let said = format!("{error} {error:?}");
    assert!(matches!(error, ProviderError::Network(_)), "{said}");
    assert!(
        !said.contains(typed) && !said.contains("127.0.0.1"),
        "{said}"
    );
}

/// Three stand-ins at three addresses of this computer that share one
/// port, as the directory's servers share one name.
async fn three_servers() -> [Server; 3] {
    for _ in 0..20 {
        let first = Server::start().await;
        let port = first.at.port();
        let second = Server::start_at(&format!("127.0.0.2:{port}")).await;
        let third = Server::start_at(&format!("127.0.0.3:{port}")).await;
        if let (Ok(second), Ok(third)) = (second, third) {
            return [first, second, third];
        }
    }
    panic!("no port was free at three addresses");
}

fn pool_of(servers: &[&Server], scratch: &Scratch) -> RadioProvider {
    let port = servers[0].at.port();
    let directory = Directory::pool_for_test(
        &format!("http://directory.test:{port}"),
        servers.iter().map(|server| server.at).collect(),
    );
    RadioProvider::of(directory, scratch.folder(), None)
}

#[tokio::test]
async fn a_server_that_fails_is_passed_over_for_the_next() {
    let [first, second, third] = three_servers().await;
    let scratch = Scratch::new();
    let provider = pool_of(&[&first, &second, &third], &scratch);

    // The first of the list is the one asked, and it stays the one.
    for _ in 0..2 {
        provider
            .search(&SearchQuery::new("jazz"))
            .await
            .expect("a search");
    }
    assert_eq!(first.take().len(), 2);
    assert!(second.take().is_empty() && third.take().is_empty());

    // Out of order: the same question goes to the next, which is then
    // the one asked.
    first.world().status = Some(503);
    let found = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect("the next server answered");
    assert_eq!(found.tracks().count(), 3);
    assert_eq!((first.take().len(), second.take().len()), (1, 1));
    provider.home().await.expect("a page");
    assert!(first.take().is_empty());
    assert_eq!(second.take().len(), 2);
    assert!(third.take().is_empty());

    // What every server would say the same is asked of one only.
    let error = stream_of(&provider, NOBODYS).await.expect_err("not listed");
    assert!(matches!(error, ProviderError::NotFound(_)), "{error:?}");
    second.world().status = Some(404);
    assert!(provider.search(&SearchQuery::new("jazz")).await.is_err());
    assert_eq!(second.take().len(), 2);
    assert!(third.take().is_empty() && first.take().is_empty());
}

/// One whose web server is up and whose directory behind it is not.
#[tokio::test]
async fn a_server_that_answers_with_a_page_is_passed_over_as_well() {
    let [first, second, third] = three_servers().await;
    let scratch = Scratch::new();
    let provider = pool_of(&[&first, &second, &third], &scratch);
    first.world().body = Some(b"<html>Back in a moment</html>".to_vec());
    second.world().status = Some(302);
    let found = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect("the third server answered");
    assert_eq!(found.tracks().count(), 3);
    assert_eq!((first.take().len(), second.take().len()), (1, 1));
    provider.home().await.expect("a page");
    assert!(first.take().is_empty() && second.take().is_empty());
}

#[tokio::test]
async fn a_question_is_put_to_three_servers_and_no_more() {
    let [first, second, third] = three_servers().await;
    let scratch = Scratch::new();
    for server in [&first, &second, &third] {
        server.world().status = Some(500);
    }
    // The list names them over and over, as a look-up may.
    let provider = pool_of(&[&first, &second, &third, &first, &second], &scratch);
    let error = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect_err("all are out of order");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    let asked = first.take().len() + second.take().len() + third.take().len();
    assert_eq!(asked, 3);

    // With no server found there is nobody to ask.
    let directory = Directory::pool_for_test("http://directory.test:9", Vec::new());
    let provider = RadioProvider::of(directory, scratch.folder(), None);
    let error = provider.home().await.expect_err("no server");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
}

#[tokio::test]
async fn a_station_in_the_listeners_own_network_is_no_station_of_the_directory() {
    let [first, second, third] = three_servers().await;
    let scratch = Scratch::new();
    let rows = json!([
        {
            "stationuuid": NOBODYS, "name": "The router", "lastcheckok": 1,
            "url_resolved": "http://192.168.1.1/admin?reboot=1",
        },
        {
            "stationuuid": SMOOTH, "name": "This computer", "lastcheckok": 1,
            "url_resolved": "http://127.0.0.1:631/printers",
        },
        {
            "stationuuid": SWISS, "name": "Out in the world", "lastcheckok": 1,
            "url_resolved": "http://stream.example/live",
            "favicon": "https://10.0.0.7/icon.png",
        },
    ]);
    first.world().found = Some(rows.clone());
    // The directory itself, as far as the provider knows.
    let provider = pool_of(&[&first, &second, &third], &scratch);
    let found = provider
        .search(&SearchQuery::new("a"))
        .await
        .expect("a search");
    assert_eq!(titles(&found.shelves[0].items), ["Out in the world"]);
    assert!(found.tracks().all(|track| track.artwork.0.is_empty()));

    // Only a directory that is itself on this computer may point there.
    let stand_in = Server::start().await;
    stand_in.world().found = Some(rows);
    let found = stand_in
        .provider(&scratch)
        .search(&SearchQuery::new("a"))
        .await
        .expect("a search");
    assert_eq!(found.tracks().count(), 3);
}

#[test]
fn the_country_is_read_from_the_language_settings() {
    assert_eq!(country_in("pt_PT.UTF-8").as_deref(), Some("PT"));
    assert_eq!(country_in("de_CH").as_deref(), Some("CH"));
    assert_eq!(country_in("sr_RS.UTF-8@latin").as_deref(), Some("RS"));
    assert_eq!(country_in("en_US@euro").as_deref(), Some("US"));
    for none in [
        "", "C", "POSIX", "C.UTF-8", "en", "en_", "en_us", "en_USA", "_", "en_U1",
    ] {
        assert_eq!(country_in(none), None, "{none:?}");
    }
}

#[test]
fn only_a_stand_in_on_this_computer_takes_the_place_of_the_directory() {
    let folder = Path::new("/nonexistent/azmusic-radio");
    assert!(RadioProvider::with_directory("http://127.0.0.1:8080", folder).is_some());
    for elsewhere in [
        "https://all.api.radio-browser.info",
        "http://radio.example",
        "http://192.168.1.2:8080",
        "nothing",
    ] {
        assert!(RadioProvider::with_directory(elsewhere, folder).is_none());
    }
    // Making the real one asks nothing and makes no folder.
    let real = RadioProvider::new(folder);
    assert_eq!(real.id().as_str(), "radio");
    assert!(!folder.exists());
}

/// The one test that asks the directory itself, for whoever wants to see
/// that its servers are still found and still answer as recorded: four
/// requests, run by hand and never in a loop.
/// `cargo test -p azmusic-provider-radio the_directory_itself -- --ignored`
#[tokio::test]
#[ignore = "asks the real directory: by hand, and seldom"]
async fn the_directory_itself_is_found_and_answers() {
    let scratch = Scratch::new();
    let provider = RadioProvider::new(scratch.folder());
    let found = provider
        .search(&SearchQuery::new("jazz"))
        .await
        .expect("the directory answers a search");
    let first = found.tracks().next().expect("it knows a station for jazz");
    assert_eq!(first.id.provider().as_str(), "radio");
    assert!(station::is_uuid(first.id.raw()));
    // From what the search said: nothing more is asked.
    let stream = stream_of(&provider, first.id.raw())
        .await
        .expect("it plays");
    assert!(stream.live);
    assert!(stream.url.starts_with("http"));
    let genres = provider.moods().await.expect("genres and countries");
    assert_eq!(shelves(&genres), ["Genres", "Countries"]);
    let page = provider.explore().await.expect("what was started lately");
    assert_eq!(shelves(&page), ["Listened to just now"]);
}
