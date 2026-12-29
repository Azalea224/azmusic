// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the provider against a stand-in for the servers feeds are on.
//!
//! The shows, the hosts and the episodes are made up; the shapes are those
//! real feeds have, the ugly ones included.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use azmusic_provider::testkit::check_conformance;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// A folder of a test's own, gone when the test is.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-podcasts-{}-{made}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// The files in it, those of its folder of shows included.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = [self.0.clone(), self.0.join("shows")]
            .iter()
            .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten())
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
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

/// What the stand-in has at a path.
#[derive(Clone)]
struct Has {
    status: u16,
    headers: String,
    body: Arc<Vec<u8>>,
    /// How long it takes to begin its answer.
    after: Duration,
}

impl Has {
    fn body(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: String::new(),
            body: Arc::new(body.into()),
            after: Duration::ZERO,
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            ..Self::body("<html>Nothing here</html>")
        }
    }

    fn redirect(status: u16, to: &str) -> Self {
        Self::status(status).with("Location", to)
    }

    fn with(mut self, name: &str, value: &str) -> Self {
        let _ = write!(self.headers, "{name}: {value}\r\n");
        self
    }

    fn after(mut self, after: Duration) -> Self {
        self.after = after;
        self
    }
}

const NEVER: Duration = Duration::from_secs(3600);
/// How long a look at many feeds may go without hearing from one more.
const PATIENCE_WITH_ONE: Duration = Duration::from_secs(20);

#[derive(Default)]
struct World {
    has: HashMap<String, Has>,
    /// The requests, as they were sent.
    seen: Vec<String>,
    asking: usize,
    most_asking: usize,
}

struct Server {
    address: String,
    world: Arc<Mutex<World>>,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let world = Arc::new(Mutex::new(World::default()));
        let served = Arc::clone(&world);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let world = Arc::clone(&served);
                tokio::spawn(async move {
                    let _ = serve(stream, &world).await;
                });
            }
        });
        Self { address, world }
    }

    fn put(&self, path: &str, has: Has) {
        lock(&self.world).has.insert(path.to_owned(), has);
    }

    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    /// The requests since the last time they were taken.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.world).seen)
    }

    /// The paths of the same.
    fn paths(&self) -> Vec<String> {
        let seen = self.take();
        let path = |request: &String| request.split(' ').nth(1).unwrap_or_default().to_owned();
        seen.iter().map(path).collect()
    }
}

async fn serve(mut stream: TcpStream, world: &Mutex<World>) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        let mut chunk = [0; 4096];
        let got = stream.read(&mut chunk).await?;
        // Someone is trying https, which this does not speak.
        if got == 0 || (bytes.is_empty() && chunk[0] == 0x16) {
            return Ok(());
        }
        bytes.extend_from_slice(&chunk[..got]);
    }
    let request = String::from_utf8_lossy(&bytes).into_owned();
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut has = {
        let mut world = lock(world);
        world.asking += 1;
        world.most_asking = world.most_asking.max(world.asking);
        world.seen.push(request.clone());
        let has = world.has.get(&path).cloned();
        has.unwrap_or_else(|| Has::status(404))
    };
    tokio::time::sleep(has.after).await;
    // As a server does that knows its own mark again.
    let same = request
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find(|(name, _)| name.eq_ignore_ascii_case("if-none-match"))
        .is_some_and(|(_, mark)| has.headers.contains(&format!("ETag: {mark}\r\n")));
    if same {
        has.status = 304;
        has.body = Arc::default();
    }
    let head = format!(
        "HTTP/1.1 {} Whatever\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
        has.status,
        has.headers,
        has.body.len()
    );
    lock(world).asking -= 1;
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&has.body).await?;
    stream.shutdown().await
}

/// A show in the usual shape with episodes called by their numbers, the
/// newest first and one a day.
fn show(title: &str, numbers: impl DoubleEndedIterator<Item = u32>) -> String {
    let items: String = numbers.rev().map(item).collect();
    wrapped(title, &items)
}

fn wrapped(title: &str, items: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
  xmlns:content="http://purl.org/rss/1.0/modules/content/">
<channel>
  <title>{title}</title>
  <link>https://keepers.example/</link>
  <description><![CDATA[<p>Two keepers &amp; one <b>lamp</b>.</p>]]></description>
  <image><url>http://keepers.example/small.jpg</url><title>Not the title</title></image>
  <itunes:image href="https://keepers.example/lamp.jpg"/>
  <itunes:author>Vale &amp; Finch</itunes:author>
  <itunes:owner><itunes:name>Nobody asked</itunes:name></itunes:owner>
  {items}
</channel></rss>"#
    )
}

fn item(number: u32) -> String {
    let (month, day) = (number / 28 % 12, number % 28 + 1);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][month as usize];
    let year = 2020 + number / 336;
    format!(
        "<item><title>Night {number}</title><guid isPermaLink=\"false\">night-{number}</guid>\
         <pubDate>Mon, {day:02} {month} {year} 21:00:00 +0000</pubDate>\
         <itunes:duration>1:01:{:02}</itunes:duration>\
         <description>What happened on night {number}.</description>\
         <enclosure url=\"/audio/{number}.mp3\" length=\"1\" type=\"audio/mpeg\"/></item>\n",
        number % 60
    )
}

fn quick() -> Limits {
    Limits {
        connect: Duration::from_secs(5),
        silence: Duration::from_millis(400),
        whole: Duration::from_secs(5),
        ..Limits::default()
    }
}

fn provider(folder: &Scratch) -> PodcastsProvider {
    PodcastsProvider::with(folder.path().into(), quick(), PATIENCE)
}

fn podcasts_in(results: &SearchResults) -> Vec<Podcast> {
    let items = results.shelves.iter().flat_map(|shelf| &shelf.items);
    items
        .filter_map(|item| match item {
            Item::Podcast(podcast) => Some(podcast.clone()),
            _ => None,
        })
        .collect()
}

fn titles(items: &[Item]) -> Vec<&str> {
    items
        .iter()
        .map(|item| match item {
            Item::Podcast(podcast) => podcast.title.as_str(),
            Item::Episode(episode) => episode.track.title.as_str(),
            other => panic!("nothing else is ever listed: {other:?}"),
        })
        .collect()
}

impl PodcastsProvider {
    async fn found(&self, address: &str) -> Result<Podcast> {
        let results = self.search(&SearchQuery::new(address)).await?;
        let mut podcasts = podcasts_in(&results);
        assert_eq!(podcasts.len(), 1, "an address is that of one show");
        Ok(podcasts.remove(0))
    }

    /// Finds a show and follows it.
    async fn follow(&self, address: &str) -> PodcastId {
        let podcast = self.found(address).await.expect("a show");
        self.subscribe(&podcast.id).await.expect("it is followed");
        podcast.id
    }

    async fn episodes(&self, id: &PodcastId) -> Vec<azmusic_model::Episode> {
        self.podcast(id).await.expect("the show opens").1
    }

    /// Makes as though every feed had been asked long ago.
    async fn let_time_pass(&self) {
        let mut state = lock(&self.inner.kept().await.state);
        let State {
            followed,
            looked_at,
            ..
        } = &mut *state;
        for one in followed.iter_mut().chain(looked_at) {
            one.entry.asked = 0;
        }
    }

    async fn audio(&self, track: &TrackId) -> Result<StreamDescriptor> {
        match self.playback(track, &ResolveOptions::default()).await? {
            Playback::Stream(stream) => Ok(stream),
            Playback::Session(_) => panic!("there is no player here"),
        }
    }
}

#[tokio::test]
async fn the_provider_conforms() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=3)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    let known = provider.episodes(&id).await[0].track.id.clone();
    check_conformance(&provider, &known).await;
}

#[tokio::test]
async fn a_provider_that_follows_nothing_answers_with_nothing() {
    let folder = Scratch::new();
    let provider = provider(&folder);
    assert!(!folder.path().exists(), "making one touches no disk");
    assert_eq!(provider.home().await.expect("a page").shelves, []);
    let library = provider.library(LibrarySection::Podcasts).await;
    assert_eq!(library.expect("a list"), []);
    let found = provider.search(&SearchQuery::new("lamp")).await;
    assert_eq!(found.expect("an answer"), SearchResults::default());
    assert_eq!(provider.refresh().await, Refreshed::default());
}

#[tokio::test]
async fn a_feeds_address_gives_the_show() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp &amp; Oil", 1..=3)));
    let provider = provider(&folder);
    let podcast = provider.found(&server.at("/feed")).await.expect("a show");
    assert_eq!(podcast.title, "The Lamp & Oil");
    assert_eq!(podcast.author.as_deref(), Some("Vale & Finch"));
    assert_eq!(
        podcast.description.as_deref(),
        Some("Two keepers & one lamp.")
    );
    assert_eq!(podcast.artwork.0[0].url, "https://keepers.example/lamp.jpg");
    assert!(text::is_digest(podcast.id.raw()), "{}", podcast.id);

    let episodes = provider.episodes(&podcast.id).await;
    let shown: Vec<&str> = episodes.iter().map(|it| it.track.title.as_str()).collect();
    assert_eq!(shown, ["Night 3", "Night 2", "Night 1"]);
    let first = &episodes[0];
    assert_eq!(first.published.as_deref(), Some("Jan 4, 2020"));
    assert_eq!(
        first.description.as_deref(),
        Some("What happened on night 3.")
    );
    assert_eq!(first.track.artist_line(), "Vale & Finch");
    assert_eq!(first.track.duration, Some(Duration::from_secs(3663)));
    let album = first.track.album.as_ref().expect("the show");
    assert_eq!((album.title.as_str(), &album.id), ("The Lamp & Oil", &None));

    let audio = provider.audio(&first.track.id).await.expect("it plays");
    assert_eq!(audio.url, server.at("/audio/3.mp3"));
    assert_eq!(audio.duration, first.track.duration);
    let looked_up = provider.track(&first.track.id).await.expect("a track");
    assert_eq!(looked_up, first.track);

    let requests = server.take();
    assert_eq!(requests.len(), 1, "one look is enough for all of it");
    let agent = format!("user-agent: azmusic/{}\r\n", env!("CARGO_PKG_VERSION"));
    assert!(
        requests[0].to_lowercase().contains(&agent),
        "{}",
        requests[0]
    );

    // Looked at, not followed: nothing is listed and nothing kept.
    assert_eq!(provider.subscriptions().await, []);
    assert_eq!(folder.names(), ["lock"]);
}

/// The player asks for an episode as the feed was asked for: past the
/// system's proxy where the audio is on the user's own network.
#[tokio::test]
async fn an_episode_at_home_is_said_to_be_from_the_user_s_own_server() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let feed = show("The Lamp", 1..=2).replace("/audio/1.mp3", "https://cdn.example/1.mp3");
    server.put("/feed", Has::body(feed));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    let episodes = provider.episodes(&id).await;
    let mut from = Vec::new();
    for episode in &episodes {
        let audio = provider.audio(&episode.track.id).await.expect("it plays");
        from.push((audio.url, audio.own_server));
    }
    let at_home = OwnServer { direct: true };
    assert_eq!(
        from,
        [
            (server.at("/audio/2.mp3"), Some(at_home)),
            ("https://cdn.example/1.mp3".into(), None),
        ]
    );
}

#[tokio::test]
async fn a_followed_show_is_there_in_the_next_run_without_asking() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=3)));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    first.subscribe(&id).await.expect("twice is no error");
    let episodes = first.episodes(&id).await;
    drop(first);
    server.take();

    let second = provider(&folder);
    assert!(second.is_subscribed(&id).await);
    let library = second.library(LibrarySection::Podcasts).await;
    assert_eq!(titles(&library.expect("a list")), ["The Lamp"]);
    assert_eq!(second.episodes(&id).await, episodes);
    let audio = second.audio(&episodes[0].track.id).await;
    assert_eq!(audio.expect("it plays").url, server.at("/audio/3.mp3"));
    assert_eq!(server.take(), [""; 0], "it was asked a moment ago");

    second.unsubscribe(&id).await.expect("it goes");
    second.unsubscribe(&id).await.expect("twice is no error");
    assert!(!second.is_subscribed(&id).await);
    assert_eq!(second.episodes(&id).await, episodes, "the page stays open");
    assert_eq!(folder.names(), ["lock", "subscriptions.json"]);
    drop(second);
    let third = provider(&folder);
    assert_eq!(third.subscriptions().await, []);
    let gone = third.podcast(&id).await;
    assert!(matches!(gone, Err(ProviderError::NotFound(_))), "{gone:?}");
}

#[tokio::test]
async fn words_are_looked_for_in_what_is_followed() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/lamp", Has::body(show("The Lámp", 1..=3)));
    server.put("/tide", Has::body(show("Tide Table", 2..=4)));
    let provider = provider(&folder);
    provider.follow(&server.at("/lamp")).await;
    provider.follow(&server.at("/tide")).await;
    server.take();
    let search = async |text: &str, filter| {
        let query = SearchQuery {
            text: text.into(),
            filter,
        };
        let results = provider.search(&query).await.expect("an answer");
        let shelves = results.shelves.into_iter();
        shelves
            .flat_map(|shelf| {
                titles(&shelf.items)
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(search(" LAMP ", None).await, ["The Lámp"]);
    assert_eq!(search("night 4", None).await, ["Night 4"]);
    assert_eq!(search("tide night 2", None).await, ["Night 2"]);
    assert_eq!(
        search("e", Some(SearchFilter::Podcasts)).await,
        ["The Lámp", "Tide Table"]
    );
    assert_eq!(search("tide", Some(SearchFilter::Episodes)).await, [""; 0]);
    assert_eq!(search("night", Some(SearchFilter::Albums)).await, [""; 0]);
    assert_eq!(search("  ", None).await, [""; 0]);
    assert_eq!(server.take(), [""; 0], "words are asked of nobody");
}

#[tokio::test]
async fn a_page_leads_to_the_feed_it_names() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let page = |feed: &str| {
        format!(
            "<!DOCTYPE html><html><head><title>The Lamp</title><link rel=\"alternate\" \
             type=\"application/rss+xml\" href=\"{feed}\"></head><body>Hello<br></body></html>"
        )
    };
    server.put("/site", Has::body(page("/feed")));
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    server.put("/bare", Has::body("<html><p>No feed</p></html>"));
    server.put("/again", Has::body(page("/site")));
    let provider = provider(&folder);
    let by_page = provider.found(&server.at("/site")).await.expect("a show");
    assert_eq!(server.paths(), ["/site", "/feed"]);
    let by_feed = provider.found(&server.at("/feed")).await.expect("a show");
    assert_eq!(by_page, by_feed);
    assert_eq!(server.paths(), [""; 0]);

    for (path, asked) in [("/bare", 1), ("/again", 2), ("/none", 1)] {
        let error = provider.found(&server.at(path)).await.expect_err("no show");
        assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
        assert!(!error.to_string().contains(&server.address), "{error}");
        assert_eq!(server.paths().len(), asked, "one step from a page");
    }
}

#[tokio::test]
async fn a_feed_with_nothing_to_play_is_no_podcast() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let items = "<item><title>Words only</title></item><item><title>A picture</title>\
        <enclosure url='/a.jpg' type='image/jpeg'/></item><item><title>A list</title>\
        <enclosure url='/a.m3u' type='audio/x-mpegurl'/></item><item><title>A file</title>\
        <enclosure url='file:///etc/passwd' type='audio/mpeg'/></item><item/>";
    server.put("/blog", Has::body(wrapped("A Blog", items)));
    let error = provider(&folder).found(&server.at("/blog")).await;
    let error = error.expect_err("no show").to_string();
    assert!(error.contains("no episodes"), "{error}");
}

#[tokio::test]
async fn a_feed_is_asked_again_only_when_it_is_due_and_only_for_what_is_new() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let marked = |feed: String, mark: &str| {
        Has::body(feed)
            .with("ETag", mark)
            .with("Last-Modified", "Tue, 15 Dec 2026 21:00:00 GMT")
    };
    server.put("/feed", marked(show("The Lamp", 1..=3), "\"one\""));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    server.take();
    for _ in 0..3 {
        provider.episodes(&id).await;
        provider.refresh().await;
    }
    assert_eq!(server.take(), [""; 0]);

    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await.len(), 3);
    let requests = server.take();
    assert_eq!(requests.len(), 1);
    let request = requests[0].to_lowercase();
    assert!(request.contains("if-none-match: \"one\"\r\n"), "{request}");
    let since = "if-modified-since: tue, 15 dec 2026 21:00:00 gmt\r\n";
    assert!(request.contains(since), "{request}");
    provider.episodes(&id).await;
    assert_eq!(server.take(), [""; 0], "no news counts as an answer");
    assert_eq!(provider.subscriptions().await[0].trouble, None);

    server.put("/feed", marked(show("The Lamp", 1..=5), "\"two\""));
    provider.let_time_pass().await;
    let refreshed = provider.refresh().await;
    let wanted = Refreshed {
        asked: 1,
        new_episodes: 2,
        ..Refreshed::default()
    };
    assert_eq!(refreshed, wanted);
    assert_eq!(provider.episodes(&id).await.len(), 5);
    drop(provider);
    // The marks are kept with the episodes they were given for.
    let provider = self::provider(&folder);
    provider.let_time_pass().await;
    server.take();
    assert_eq!(provider.episodes(&id).await.len(), 5);
    assert!(server.take()[0].contains("\"two\""));
    // Without the episodes the marks are of no use.
    drop(provider);
    std::fs::remove_file(folder.file(&format!("shows/{}.json", id.raw()))).expect("it is there");
    let provider = self::provider(&folder);
    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await.len(), 5);
    assert!(!server.take()[0].contains("\"two\""));
}

#[tokio::test]
async fn two_that_want_a_show_at_once_make_one_request() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let slow = Has::body(show("The Lamp", 1..=3)).after(Duration::from_millis(60));
    server.put("/feed", slow);
    let provider = provider(&folder);
    let address = server.at("/feed");
    let (one, other) = tokio::join!(provider.found(&address), provider.found(&address));
    assert_eq!(one.expect("a show"), other.expect("a show"));
    assert_eq!(server.paths(), ["/feed"]);
}

#[tokio::test]
async fn feeds_are_asked_a_few_at_a_time() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let mut list = String::from("<opml version='1.0'><body>");
    for number in 0..12 {
        let path = format!("/feed/{number}");
        let feed = show(&format!("Show {number}"), 1..=2);
        server.put(&path, Has::body(feed).after(Duration::from_millis(30)));
        let address = server.at(&path);
        let _ = write!(list, "<outline text='Named {number}' xmlUrl='{address}'/>");
    }
    let _ = write!(list, "<outline xmlUrl='{}'/>", server.at("/feed/3"));
    list.push_str("</body></opml>");
    let provider = provider(&folder);
    let imported = provider.import_opml(list.clone().into_bytes()).await;
    let wanted = Imported {
        added: 12,
        already: 1,
        left_out: 0,
    };
    assert_eq!(imported, Ok(wanted));
    assert_eq!(server.take(), [""; 0], "importing asks nobody");
    let shows = provider.subscriptions().await;
    assert_eq!(shows[0].podcast.title, "Named 0");
    assert_eq!((shows[0].episodes, &shows[0].trouble), (0, &None));

    let refreshed = provider.refresh().await;
    let wanted = Refreshed {
        asked: 12,
        first_heard: 12,
        ..Refreshed::default()
    };
    assert_eq!(
        refreshed, wanted,
        "none of it is new, and all of it is news"
    );
    let most = lock(&server.world).most_asking;
    assert!((2..=AT_ONCE).contains(&most), "{most} at a time");
    let shows = provider.subscriptions().await;
    assert_eq!(
        (shows[0].podcast.title.as_str(), shows[0].episodes),
        ("Show 0", 2)
    );

    let again = provider
        .import_opml(list.into_bytes())
        .await
        .expect("a list");
    assert_eq!((again.added, again.already), (0, 13));
    let error = provider.import_opml(b"<html></html>".to_vec()).await;
    assert!(error.is_err());
}

#[tokio::test]
async fn a_show_that_has_moved_is_known_in_a_list_by_either_address() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/old", Has::body(show("The Lamp", 1..=2)));
    server.put("/new", Has::body(show("The Lamp", 1..=2)));
    let provider = provider(&folder);
    provider.follow(&server.at("/old")).await;
    server.put("/old", Has::redirect(301, "/new"));
    provider.let_time_pass().await;
    provider.refresh().await;
    let mut list = String::from("<opml><body>");
    for path in ["/old", "/new", "/other", "/other"] {
        let _ = write!(list, "<outline xmlUrl='{}'/>", server.at(path));
    }
    let imported = provider.import_opml(list.into_bytes()).await;
    let imported = imported.expect("a list");
    assert_eq!((imported.added, imported.already), (1, 3));
}

#[tokio::test]
async fn an_imported_show_that_cannot_be_had_says_why() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let list = format!("<opml><outline xmlUrl='{}'/></opml>", server.at("/gone"));
    let provider = provider(&folder);
    let imported = provider.import_opml(list.into_bytes()).await;
    assert_eq!(imported.expect("a list").added, 1);
    let podcast = provider.subscriptions().await.remove(0).podcast;
    assert_eq!(podcast.title, "127.0.0.1");
    for asked in [1, 0] {
        let error = provider.podcast(&podcast.id).await.expect_err("no show");
        assert!(
            error.to_string().contains("no podcast at that address"),
            "{error}"
        );
        assert_eq!(server.take().len(), asked, "why is remembered");
    }
    assert!(provider.subscriptions().await[0].trouble.is_some());
}

#[tokio::test]
async fn a_server_that_fails_leaves_the_episodes_there_are() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=3)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    let before = provider.episodes(&id).await;
    let empty = wrapped("The Lamp", "");
    for (has, trouble) in [
        (Has::status(404), true),
        (Has::status(403), true),
        (Has::status(429).with("Retry-After", "7200"), true),
        (Has::status(503), true),
        (Has::body("<!doctype html><html><p>Parked</p></html>"), true),
        (Has::body(""), true),
        (Has::body("\u{0}\u{1}\u{2} not xml at all"), true),
        (Has::body(empty), true),
        (Has::redirect(302, "/feed"), true),
        (Has::redirect(302, "file:///etc/passwd"), true),
        (Has::status(302), true),
        (Has::body(show("The Lamp", 1..=3)).after(NEVER), true),
        (Has::body(show("The Lamp", 1..=3)), false),
    ] {
        let status = has.status;
        server.put("/feed", has);
        provider.let_time_pass().await;
        let refreshed = provider.refresh().await;
        assert_eq!(refreshed.asked, 1);
        assert_eq!(provider.episodes(&id).await, before, "after {status}");
        let kept = provider.subscriptions().await.remove(0);
        assert_eq!(
            kept.trouble.is_some(),
            trouble,
            "{status}: {:?}",
            kept.trouble
        );
        let words = kept.trouble.unwrap_or_default();
        assert!(!words.contains(&server.address), "{words}");
    }
}

#[tokio::test]
async fn a_slow_server_does_not_hold_up_a_page_there_is_something_for() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=3)));
    let patience = Duration::from_millis(100);
    let provider = PodcastsProvider::with(folder.path().into(), quick(), patience);
    let id = provider.follow(&server.at("/feed")).await;
    let slow = Has::body(show("The Lamp", 1..=4)).after(Duration::from_millis(300));
    server.put("/feed", slow);
    provider.let_time_pass().await;
    let begun = Instant::now();
    assert_eq!(provider.episodes(&id).await.len(), 3);
    assert!(begun.elapsed() < Duration::from_millis(280));
    // What it said in the end is there the next time.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(provider.episodes(&id).await.len(), 4);
}

#[tokio::test]
async fn a_server_that_never_answers_is_given_up_on() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body("").after(NEVER));
    let error = provider(&folder).found(&server.at("/feed")).await;
    let error = error.expect_err("no show");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
}

#[tokio::test]
async fn what_a_stranger_names_does_not_lead_home_by_a_name() {
    let (server, folder) = (Server::start().await, Scratch::new());
    // Two public names that somebody pointed at this computer.
    let port = server.address.rsplit(':').next().expect("a port");
    let typed = |path: &str| format!("http://shows.at-home.example:{port}{path}");
    let other = |path: &str| format!("http://router.at-home.example:{port}{path}");
    let page = format!(
        "<html><link rel='alternate' type='application/rss+xml' href='{}'></html>",
        other("/stolen")
    );
    let moving = format!(
        "<itunes:new-feed-url>{}</itunes:new-feed-url>{}",
        other("/stolen"),
        item(1)
    );
    server.put("/stolen", Has::body(show("Stolen", 1..=1)));
    server.put("/feed", Has::redirect(301, "/there"));
    server.put("/there", Has::body(show("The Lamp", 1..=2)));
    server.put("/away", Has::redirect(302, &other("/stolen")));
    server.put("/page", Has::body(page));
    server.put("/moving", Has::body(wrapped("The Tide", &moving)));
    let provider = provider(&folder);

    // What the user typed may be on their own network, and may lead on
    // to where it is on the same host.
    let id = provider.follow(&typed("/feed")).await;
    assert_eq!(server.paths(), ["/feed", "/there"]);
    for (path, asked) in [("/away", "/away"), ("/page", "/page")] {
        let error = provider.found(&typed(path)).await.expect_err("no show");
        assert!(error.to_string().contains("does not follow"), "{error}");
        assert_eq!(server.paths(), [asked]);
    }
    let moving = provider.found(&typed("/moving")).await.expect("a show");
    assert_eq!(moving.title, "The Tide");
    assert_eq!(server.paths(), ["/moving"]);

    // A link is anyone's word, from the first step on.
    let link = format!("feed://shows.at-home.example:{port}/linked");
    let Some(LinkTarget::Podcast(linked)) = provider.link_target(&link) else {
        panic!("a link to a feed");
    };
    assert!(provider.podcast(&linked).await.is_err());
    let plain = Place::strangers(Url::parse(&typed("/there")).expect("an address"));
    let look = provider.inner.look(&[plain], &Marks::default(), true).await;
    let error = look.err().expect("it is not asked").error;
    assert!(error.to_string().contains("does not follow"), "{error}");
    assert_eq!(server.paths(), [""; 0]);

    // So is an address a followed show was moved to, in the next run too.
    provider.let_time_pass().await;
    assert_eq!(provider.refresh().await.failed, 0);
    server.take();
    lock(&provider.inner.kept().await.state).followed[0]
        .entry
        .strangers = true;
    provider.inner.write(write_standing).await;
    drop(provider);
    let provider = self::provider(&folder);
    provider.let_time_pass().await;
    assert_eq!(provider.refresh().await.failed, 1);
    assert_eq!(server.paths(), [""; 0]);
    assert_eq!(provider.episodes(&id).await.len(), 2);
}

#[tokio::test]
async fn an_address_goes_out_in_the_clear_only_where_no_connection_is_taken() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed?token=7", Has::body(show("The Lamp", 1..=2)));
    let plain = server.at("/feed?token=7");
    let limits = Limits {
        connect: Duration::from_millis(300),
        ..quick()
    };
    let provider = PodcastsProvider::with(folder.path().into(), limits, PATIENCE);
    let look = async |encrypted: &str| {
        let places = [encrypted, &plain].map(|url| Place::own(Url::parse(url).expect("one")));
        let look = provider.inner.look(&places, &Marks::default(), true).await;
        look.map(|_| ())
            .map_err(|failure| failure.error.to_string())
    };

    // Nobody listens there, and nobody else can: the port is taken for as
    // long as the test runs, and a connection to it refused. One that was
    // only free a moment ago may be another test's server by now.
    let held = tokio::net::TcpSocket::new_v4().expect("a socket");
    held.bind("127.0.0.1:0".parse().expect("an address"))
        .expect("a port");
    let nobody = held.local_addr().expect("an address");
    assert_eq!(
        look(&format!("https://{nobody}/feed?token=7")).await,
        Ok(())
    );
    assert_eq!(server.take().len(), 1);

    // The connection is taken, and the encryption fails or never comes.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let silent = (silent.local_addr().expect("an address"), silent);
    for encrypted in [
        plain.replace("http://", "https://"),
        format!("https://{}/feed?token=7", silent.0),
    ] {
        let error = look(&encrypted).await.expect_err("it is not asked");
        assert!(error.contains("put http:// in front"), "{error}");
        assert!(!error.contains("token"), "{error}");
        assert_eq!(server.take(), [""; 0], "nothing in the clear");
    }

    // And so it goes for what is typed.
    let typed = plain.replace("http://", "feed://");
    assert!(provider.found(&typed).await.is_err());
    assert_eq!(server.take(), [""; 0]);
    assert!(provider.found(&plain).await.is_ok(), "asked for as it is");
}

#[tokio::test]
async fn redirects_are_followed_to_an_end() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::redirect(302, "/b"));
    server.put("/b", Has::redirect(301, "/c"));
    server.put("/c", Has::body(show("The Lamp", 1..=1)));
    server.put("/round", Has::redirect(301, "/about"));
    server.put("/about", Has::redirect(301, "/round"));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    assert_eq!(server.paths(), ["/feed", "/b", "/c"]);
    // The first step was not for good, so the show stays where it was.
    provider.let_time_pass().await;
    provider.episodes(&id).await;
    assert_eq!(server.paths(), ["/feed", "/b", "/c"]);

    let error = provider
        .found(&server.at("/round"))
        .await
        .expect_err("no end");
    assert!(error.to_string().contains("circles"), "{error}");
    assert_eq!(server.paths().len(), 6);
}

#[tokio::test]
async fn a_show_that_moves_stays_the_show_it_was() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/old", Has::body(show("The Lamp", 1..=2)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/old")).await;
    let before = provider.episodes(&id).await;
    server.take();

    // For good, by a redirect.
    server.put("/old", Has::redirect(301, "/new"));
    server.put("/new", Has::body(show("The Lamp", 1..=2)));
    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await, before);
    assert_eq!(server.paths(), ["/old", "/new"]);

    // And by the feed's own word, once there is a feed there.
    let moving = |to: &str| {
        let to = server.at(to);
        let items = format!("<itunes:new-feed-url>{to}</itunes:new-feed-url>{}", item(2));
        Has::body(wrapped("The Lamp", &(items + &item(1))))
    };
    server.put("/new", moving("/nowhere"));
    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await, before);
    assert_eq!(server.paths(), ["/new", "/nowhere"]);
    server.put("/new", moving("/newest"));
    server.put("/newest", moving("/newest"));
    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await, before);
    assert_eq!(server.paths(), ["/new", "/newest"]);

    // The new address finds the show there is.
    provider.let_time_pass().await;
    let found = provider.found(&server.at("/newest")).await.expect("a show");
    assert_eq!(found.id, id);
    assert_eq!(server.paths(), ["/newest"]);
}

#[tokio::test]
async fn what_a_feed_drops_is_gone_but_for_what_was_begun() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=4)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    let episodes = provider.episodes(&id).await;
    let begun = &episodes[3].track.id;
    let minute = Duration::from_secs(60);
    provider.set_position(begun, minute).await.expect("noted");
    server.put("/feed", Has::body(show("The Lamp", 3..=5)));
    provider.let_time_pass().await;
    let now = provider.episodes(&id).await;
    let now: Vec<&str> = now.iter().map(|it| it.track.title.as_str()).collect();
    assert_eq!(now, ["Night 5", "Night 4", "Night 3", "Night 1"]);
    // One that breaks off in the middle says nothing of the others.
    let mut broken = show("The Lamp", 5..=6);
    broken.truncate(broken.find("Night 5").expect("it is there"));
    server.put("/feed", Has::body(broken));
    provider.let_time_pass().await;
    assert_eq!(provider.episodes(&id).await.len(), 5);
}

/// A show with an ETag that is another for other episodes.
fn marked(numbers: std::ops::RangeInclusive<u32>) -> Has {
    let mark = format!("\"until-{}\"", numbers.end());
    Has::body(show("The Lamp", numbers)).with("ETag", &mark)
}

/// Has a look at the feeds given up, as when the source leaves the window,
/// just when the new episodes are about to be written: the folder is held
/// by someone else.
async fn give_up_a_look_before_it_writes(provider: &PodcastsProvider, id: &PodcastId) {
    let before = provider.subscriptions().await[0].episodes;
    let folder = provider.inner.writing.lock().await;
    let read = async {
        let kept = provider.inner.kept().await;
        let known = || {
            let state = lock(&kept.state);
            state.find(id.raw()).expect("known").show.episodes.len()
        };
        while known() == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        _ = provider.refresh() => panic!("nobody may write"),
        () = read => {}
    }
    drop(folder);
}

#[tokio::test]
async fn a_look_that_was_given_up_loses_no_episodes() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", marked(1..=2));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    server.put("/feed", marked(1..=3));
    first.let_time_pass().await;
    give_up_a_look_before_it_writes(&first, &id).await;

    // A later look finds nothing newer, and writes how the feeds stand.
    first.let_time_pass().await;
    assert_eq!(first.refresh().await.asked, 1);
    drop(first);
    let second = provider(&folder);
    assert_eq!(second.episodes(&id).await.len(), 3, "they were written");
    second.let_time_pass().await;
    second.refresh().await;
    assert_eq!(second.episodes(&id).await.len(), 3);
}

#[tokio::test]
async fn a_mark_is_not_written_ahead_of_its_episodes() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", marked(1..=2));
    server.put("/other", Has::body(show("The Oil", 1..=1)));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    let written = || std::fs::read_to_string(folder.file("subscriptions.json")).expect("a list");
    assert!(written().contains("until-2"));
    server.put("/feed", marked(1..=3));
    first.let_time_pass().await;
    give_up_a_look_before_it_writes(&first, &id).await;

    // Following another show writes the whole list. This may be the last
    // thing the run does.
    first.follow(&server.at("/other")).await;
    assert!(!written().contains("until-3"), "{}", written());
    drop(first);
    let second = provider(&folder);
    second.let_time_pass().await;
    second.refresh().await;
    assert_eq!(second.episodes(&id).await.len(), 3);
    assert!(written().contains("until-3"), "{}", written());
}

/// Hands over a list of shows of which the first never answers, and lets go
/// of the look at them once every other has, and most of that is written.
async fn cut_a_look_short(server: &Server, folder: &Scratch, shows: usize) {
    let mut list = String::from("<opml><body>");
    for number in 1..=shows {
        let path = format!("/{number}");
        let feed = show(&format!("Show {number}"), 1..=1);
        server.put(&path, Has::body(feed));
        let _ = write!(list, "<outline xmlUrl=\"{}\"/>", server.at(&path));
    }
    list.push_str("</body></opml>");
    server.put("/1", Has::status(200).after(NEVER));
    let patient = Limits {
        silence: NEVER,
        whole: NEVER,
        ..quick()
    };
    let provider = PodcastsProvider::with(folder.path().into(), patient, PATIENCE);
    provider.import_opml(list.into()).await.expect("a list");
    let others_answered = async {
        let kept = provider.inner.kept().await;
        // How many others have not answered, and how many are not written.
        let left = || {
            let list = std::fs::read_to_string(folder.file("subscriptions.json"));
            let unwritten = list.map_or(shows, |list| list.matches("\"asked\":0,").count());
            let state = lock(&kept.state);
            let others = state.followed[1..].iter();
            let silent = others.filter(|one| one.entry.asked == 0).count();
            (silent, unwritten)
        };
        // Each is a write, and a disk may take a second over one: they are
        // taken to wait for one another once nothing more comes in.
        let (mut last, mut since) = (left(), std::time::Instant::now());
        while last.0 > 0 || last.1 > BETWEEN_NOTES {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let now = left();
            if now != last {
                (last, since) = (now, std::time::Instant::now());
            }
            let quiet = since.elapsed();
            assert!(quiet < PATIENCE_WITH_ONE, "they wait for one another");
        }
    };
    tokio::select! {
        _ = provider.refresh() => panic!("one never answers"),
        () = others_answered => {}
    }
    // A write that was begun goes on, and would make the folder anew after
    // the test has removed it.
    drop(provider.inner.writing.lock().await);
}

#[tokio::test]
async fn a_feed_that_never_answers_does_not_hold_up_the_others() {
    let (server, folder) = (Server::start().await, Scratch::new());
    cut_a_look_short(&server, &folder, 40).await;
}

#[tokio::test]
async fn what_a_look_heard_before_it_was_cut_short_is_not_asked_again() {
    let (server, folder) = (Server::start().await, Scratch::new());
    cut_a_look_short(&server, &folder, 40).await;
    assert_eq!(server.take().len(), 40);
    let provider = provider(&folder);
    let asked = provider.refresh().await.asked;
    // The silent one, and the last few.
    assert!(asked <= BETWEEN_NOTES, "{asked} feeds were asked again");
    assert_eq!(server.take().len(), asked);
}

#[tokio::test]
async fn an_enormous_feed_is_read_as_far_as_the_limit() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let filler = "The wind, the oil and the glass. ".repeat(300);
    let mut feed = show("The Lamp", 1..=1);
    feed.truncate(feed.find("<item>").expect("an episode"));
    for number in (1..=2100).rev() {
        let _ = write!(
            feed,
            "{}",
            item(number).replace(
                "</item>",
                &format!("<content:encoded>{filler}</content:encoded></item>")
            )
        );
    }
    feed.push_str("</channel></rss>");
    assert!(feed.len() > 20_000_000);
    server.put("/feed", Has::body(feed));
    let provider = PodcastsProvider::with(folder.path().into(), Limits::default(), PATIENCE);
    let id = provider.follow(&server.at("/feed")).await;
    let episodes = provider.episodes(&id).await;
    assert_eq!(episodes.len(), feed::MOST_EPISODES);
    assert_eq!(episodes[0].track.title, "Night 2100");
    let file = folder.file(&format!("shows/{}.json", id.raw()));
    let kept = std::fs::metadata(file).expect("it is kept").len();
    assert!(kept < 1_000_000, "{kept} bytes for a thousand episodes");
}

#[test]
fn no_more_episodes_are_read_than_the_limit() {
    // The newest stands last here, so the newest kept is the last read.
    let feed = wrapped("The Lamp", &(1..=10_050).map(item).collect::<String>());
    let base = Url::parse("https://keepers.example/feed").expect("an address");
    let feed = feed::read(&feed, &base).expect("a feed");
    assert!(!feed.whole, "what was passed over is not taken for gone");
    let show = feed.into_show("show");
    assert_eq!(show.episodes[0].title, "Night 10000");
}

fn read(feed: &str) -> Show {
    let base = Url::parse("https://keepers.example/show/feed.xml").expect("an address");
    feed::read(feed, &base).expect("a feed").into_show("show")
}

#[tokio::test]
async fn a_hostile_document_opens_nothing_and_grows_into_nothing() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let mut bomb = String::from("<?xml version=\"1.0\"?><!DOCTYPE rss [<!ENTITY lol0 \"lol\">");
    for number in 1..=9 {
        let ten = format!("&lol{};", number - 1).repeat(10);
        let _ = write!(bomb, "<!ENTITY lol{number} \"{ten}\">");
    }
    let outside = server.at("/outside");
    let _ = write!(
        bomb,
        "<!ENTITY file SYSTEM \"file:///etc/passwd\"><!ENTITY web SYSTEM \"{outside}\">\
         <!ENTITY % more SYSTEM \"{outside}.dtd\"> %more;]>"
    );
    let body = wrapped(
        "&lol9;",
        "<item><title>A &file; B</title><description>&web;&lol9;</description>\
         <guid>one</guid><enclosure url=\"/a.mp3?x=&file;\" type=\"audio/mpeg\"/></item>",
    );
    bomb.push_str(body.split_once("?>").expect("a declaration").1);
    server.put("/feed", Has::body(bomb));
    let provider = provider(&folder);
    let podcast = provider.found(&server.at("/feed")).await.expect("a show");
    assert_eq!(podcast.title, "&lol9;");
    let episodes = provider.episodes(&podcast.id).await;
    assert_eq!(episodes[0].track.title, "A &file; B");
    assert_eq!(episodes[0].description.as_deref(), Some("&web;&lol9;"));
    assert_eq!(server.paths(), ["/feed"], "nothing it names is asked for");
}

#[test]
fn a_document_built_to_be_heavy_is_put_down() {
    let begun = Instant::now();
    let base = Url::parse("https://keepers.example/feed").expect("an address");
    let deep = format!("<rss><channel>{}", "<a>".repeat(3_000_000));
    assert!(feed::read(&deep, &base).is_some_and(|feed| !feed.whole));
    let ends = format!(
        "<rss><channel>{}{}",
        "<b>".repeat(60),
        "</c>".repeat(2_000_000)
    );
    assert!(feed::read(&ends, &base).is_some());
    let items = format!(
        "<rss><channel>{}",
        "<item><enclosure url='/a.mp3'/></item>".repeat(400_000)
    );
    // The same audio with no name is the same episode.
    let many = feed::read(&items, &base).expect("a feed");
    assert_eq!(many.into_show("show").episodes.len(), 1);
    let long = format!(
        "<rss><channel><title>{}</title>",
        "é&amp;".repeat(2_000_000)
    );
    let long = feed::read(&long, &base).expect("a feed").into_show("show");
    assert_eq!(long.title.chars().count(), feed::LONGEST_TITLE);
    assert!(
        begun.elapsed() < Duration::from_secs(20),
        "{:?}",
        begun.elapsed()
    );
}

#[test]
fn an_episode_keeps_its_id_and_shares_it_with_no_other() {
    let audio = |name: &str| format!("<enclosure url='{name}.mp3' type='audio/mpeg'/>");
    let items = [
        format!(
            "<item><title>Named</title><guid> n </guid>{}</item>",
            audio("a")
        ),
        format!("<item><title>Unnamed</title>{}</item>", audio("b")),
        format!(
            "<item><title>Same 1</title><guid>same</guid>{}</item>",
            audio("c")
        ),
        format!(
            "<item><title>Same 2</title><guid>same</guid>{}</item>",
            audio("d")
        ),
        format!(
            "<item><title>Twice</title><guid>same</guid>{}</item>",
            audio("d")
        ),
    ];
    let first = read(&wrapped("The Lamp", &items.concat())).episodes;
    let titles: Vec<&str> = first.iter().map(|it| it.title.as_str()).collect();
    assert_eq!(titles, ["Named", "Unnamed", "Same 1", "Same 2"]);
    let ids: HashSet<&str> = first.iter().map(|it| it.id.as_str()).collect();
    assert_eq!(ids.len(), 4);
    assert!(ids.iter().all(|id| text::is_digest(id)));
    assert_eq!(first[0].audio, "https://keepers.example/show/a.mp3");

    // A new address for the audio, a new title and other neighbours.
    let items = [
        format!(
            "<item><title>New</title><guid>new</guid>{}</item>",
            audio("e")
        ),
        format!(
            "<item><title>Named better</title><guid>n</guid>{}</item>",
            audio("f")
        ),
        items[1].clone(),
    ];
    let second = read(&wrapped("The Lamp", &items.concat())).episodes;
    assert_eq!(second[1].id, first[0].id);
    assert_eq!(second[2].id, first[1].id);
}

#[test]
fn the_ugly_shapes_of_feeds_are_read() {
    // No declaration, a `&` that is none, HTML nobody escaped, an end tag
    // too few and one too many, two files, and what is not the show's.
    let feed = "\u{feff}\n<rss><channel><title>Oil & Wick</title>\
        <podcast:liveItem><title>Live</title><enclosure url='/live.mp3'/></podcast:liveItem>\
        <item><title><![CDATA[&Eacute;clat <i>Lumi&egrave;re</i>]]></title>\
        <itunes:title>Not this</itunes:title>\
        <description>One<br>two <p>three</b></description>\
        <itunes:explicit>Yes</itunes:explicit><itunes:image href='/own.jpg'/>\
        <enclosure url='/film.mp4' type='video/mp4'/>\
        <enclosure url=' //cdn.example/a.mp3?a=1&b=2&amp;c=3 ' type='audio/mpeg'/>\
        <pubDate>sometime</pubDate><itunes:duration>long</itunes:duration></item>\
        <item><enclosure url='/bare.MP3' type=''/></item></channel></rss>";
    let show = read(feed);
    assert_eq!(show.title, "Oil & Wick");
    let [first, second] = &show.episodes[..] else {
        panic!("two episodes, not {:?}", show.episodes);
    };
    assert_eq!(first.title, "Éclat Lumière");
    assert_eq!(first.about.as_deref(), Some("One two three"));
    assert_eq!(first.audio, "https://cdn.example/a.mp3?a=1&b=2&c=3");
    assert_eq!(
        first.picture.as_deref(),
        Some("https://keepers.example/own.jpg")
    );
    assert!(first.explicit);
    assert_eq!((first.at, first.seconds), (None, None));
    assert_eq!(second.title, "Untitled episode");
}

#[test]
fn an_atom_feed_is_read_as_well() {
    let feed = r#"<?xml version="1.0" encoding="utf-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom"><title type="text">Tide Table</title>
        <subtitle>Water, mostly</subtitle><author><name>Wren</name><email>no</email></author>
        <logo>/logo.png</logo><id>urn:tide</id><updated>2026-12-15T21:00:00Z</updated>
        <link rel="self" href="/feed"/>
        <entry><title>High water</title><id>urn:tide:1</id>
          <author><name>A guest</name></author>
          <published>2026-12-15T21:00:00+01:00</published><updated>2026-12-20T00:00:00Z</updated>
          <link rel="alternate" type="text/html" href="/1"/>
          <link rel="enclosure" type="audio/ogg" href="/1.ogg" length="5"/>
          <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>It rose.</p>
            <p>It fell.</p></div></content></entry></feed>"#;
    let show = read(feed);
    assert_eq!(show.title, "Tide Table");
    assert_eq!(show.author.as_deref(), Some("Wren"));
    assert_eq!(show.about.as_deref(), Some("Water, mostly"));
    assert_eq!(
        show.picture.as_deref(),
        Some("https://keepers.example/logo.png")
    );
    let episode = &show.episodes[0];
    assert_eq!(episode.audio, "https://keepers.example/1.ogg");
    assert_eq!((episode.at, episode.offset), (Some(1_797_364_800), 60));
    assert_eq!(episode.about.as_deref(), Some("It rose. It fell."));
}

#[test]
fn a_document_is_read_in_the_encoding_it_is_in() {
    let feed = |encoding: &str| {
        format!("<?xml version='1.0' encoding='{encoding}'?><rss><channel><title>Lumière</title>")
    };
    let latin = |encoding: &str| -> Vec<u8> {
        let text = feed(encoding);
        let letters = text.chars().map(|c| u8::try_from(u32::from(c)));
        letters
            .map(|letter| letter.expect("a Latin letter"))
            .collect()
    };
    let wide: Vec<u8> = std::iter::once(0xfeff)
        .chain(feed("utf-16").encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut cut = feed("utf-8").into_bytes();
    cut.truncate(cut.len() - "re</title>".len() - 1);
    for (bytes, charset, is_cut, wanted) in [
        (latin("iso-8859-1"), None, false, "Lumière"),
        // What the document says of itself goes before what its server does.
        (latin("iso-8859-1"), Some("utf-8"), false, "Lumière"),
        (latin("nonsense"), Some("iso-8859-1"), false, "Lumière"),
        (latin("nonsense"), None, false, "Lumière"),
        // Said to be Latin and is not.
        (
            feed("iso-8859-1").into_bytes(),
            Some("iso-8859-1"),
            false,
            "Lumière",
        ),
        (wide, None, false, "Lumière"),
        (cut, None, true, "Lumi"),
    ] {
        let text = feed::decode(bytes, charset, is_cut);
        assert!(text.contains(wanted), "{text}");
        assert!(!text.contains('\u{fffd}'), "{text}");
    }
}

#[tokio::test]
async fn an_id_from_elsewhere_leads_to_nothing() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=1)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    server.take();
    let unknown = "0".repeat(32);
    for raw in [
        unknown.as_str(),
        "../../../etc/passwd",
        "subscriptions",
        "http://127.0.0.1/",
        id.raw(),
    ] {
        let track: TrackId = format!("podcasts:{raw}").parse().expect("an id");
        let played = provider.audio(&track).await;
        assert!(matches!(played, Err(ProviderError::NotFound(_))), "{raw}");
        assert!(provider.track(&track).await.is_err(), "{raw}");
        assert!(provider.set_played(&track, true).await.is_err(), "{raw}");
        assert_eq!(provider.position(&track).await, None);
    }
    for whole in [
        format!("podcasts:{unknown}"),
        "podcasts:../lock".into(),
        format!("ytmusic:{}", id.raw()),
    ] {
        let podcast: PodcastId = whole.parse().expect("an id");
        let opened = provider.podcast(&podcast).await;
        assert!(matches!(opened, Err(ProviderError::NotFound(_))), "{whole}");
        assert!(provider.subscribe(&podcast).await.is_err(), "{whole}");
        let _ = provider.unsubscribe(&podcast).await;
    }
    assert_eq!(server.take(), [""; 0]);
    assert!(provider.is_subscribed(&id).await);
}

#[tokio::test]
async fn positions_and_played_marks_are_kept() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=4)));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    let ids: Vec<TrackId> = first
        .episodes(&id)
        .await
        .into_iter()
        .map(|it| it.track.id)
        .collect();
    let at = Duration::from_secs;
    first.set_position(&ids[0], at(90)).await.expect("noted");
    // Too soon after the last to be written by itself.
    first.set_position(&ids[1], at(200)).await.expect("noted");
    let written = std::fs::read_to_string(folder.file("marks.json")).expect("it is there");
    assert!(written.contains(ids[0].raw()) && !written.contains(ids[1].raw()));
    first.keep_positions().await;
    first.set_position(&ids[2], at(5)).await.expect("noted");
    first.set_played(&ids[2], true).await.expect("noted");
    drop(first);

    let second = provider(&folder);
    assert_eq!(second.position(&ids[0]).await, Some(at(90)));
    assert_eq!(second.position(&ids[1]).await, Some(at(200)));
    assert_eq!(second.position(&ids[2]).await, None);
    assert!(second.is_played(&ids[2]).await);
    let home = second.home().await.expect("a page");
    let shelves: Vec<(&str, usize)> = home
        .shelves
        .iter()
        .map(|shelf| (shelf.title.as_str(), shelf.items.len()))
        .collect();
    let wanted = [
        ("Continue listening", 2),
        ("New episodes", 3),
        ("Your podcasts", 1),
    ];
    assert_eq!(shelves, wanted);
    second.set_played(&ids[2], false).await.expect("noted");
    assert!(!second.is_played(&ids[2]).await);
    // The library lists them all, played or not.
    let songs = second.library(LibrarySection::Tracks).await;
    let songs = songs.expect("a list");
    assert_eq!(titles(&songs), ["Night 4", "Night 3", "Night 2", "Night 1"]);
}

#[tokio::test]
async fn an_episode_begun_again_after_its_end_is_one_to_continue() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    let episode = first.episodes(&id).await[1].track.id.clone();
    let shelf = async |provider: &PodcastsProvider, title: &str| {
        let home = provider.home().await.expect("a page");
        let shelf = home.shelves.into_iter().find(|shelf| shelf.title == title);
        let items = shelf.map(|shelf| shelf.items).unwrap_or_default();
        titles(&items).join(", ")
    };
    let ended = Listened::ToTheEnd;
    first.note_position(&episode, ended).await.expect("noted");
    assert_eq!(shelf(&first, "Continue listening").await, "");

    let place = Duration::from_secs(700);
    let left = Listened::LeftAt(place);
    first.note_position(&episode, left).await.expect("noted");
    assert_eq!(shelf(&first, "Continue listening").await, "Night 1");
    // It was played all the same, and is not new again.
    assert!(first.is_played(&episode).await);
    assert_eq!(shelf(&first, "New episodes").await, "Night 2");
    drop(first);

    // As after any first time: the next run lists it, and a feed that
    // drops it does not take it away.
    let second = provider(&folder);
    assert_eq!(shelf(&second, "Continue listening").await, "Night 1");
    server.put("/feed", Has::body(show("The Lamp", 2..=3)));
    second.let_time_pass().await;
    assert_eq!(second.refresh().await.new_episodes, 1);
    assert_eq!(shelf(&second, "Continue listening").await, "Night 1");
    assert_eq!(second.position(&episode).await, Some(place));

    // Heard to its end again, there is nothing to go on with.
    second.note_position(&episode, ended).await.expect("noted");
    assert_eq!(shelf(&second, "Continue listening").await, "");
}

#[tokio::test]
async fn the_core_follows_and_keeps_places_through_the_trait() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=3)));
    server.put("/other", Has::body(show("The Oil", 1..=2)));
    let first = provider(&folder);
    let source: &dyn Provider = &first;
    let can = source.capabilities();
    for capability in [
        Capability::Subscriptions,
        Capability::Positions,
        Capability::SubscriptionImport,
    ] {
        assert!(can.has(capability), "{capability:?}");
    }
    let hint = source.search_hint().expect("it takes an address");
    assert!(hint.contains("address"), "{hint}");

    // A show that was only looked at says so, and is followed and let
    // go of without a request to its server.
    let podcast = first.found(&server.at("/feed")).await.expect("a show");
    assert!(!podcast.subscribed);
    let id = podcast.id;
    server.take();
    source.set_subscribed(&id, true).await.expect("followed");
    assert!(source.podcast(&id).await.expect("it opens").0.subscribed);
    let listed = source.library(LibrarySection::Podcasts).await;
    let listed = listed.expect("a list");
    assert!(matches!(&listed[..], [Item::Podcast(one)] if one.subscribed));
    let found = source.search(&SearchQuery::new("lamp")).await;
    assert!(podcasts_in(&found.expect("an answer"))[0].subscribed);
    source.set_subscribed(&id, false).await.expect("let go of");
    assert!(!source.podcast(&id).await.expect("it opens").0.subscribed);
    source.set_subscribed(&id, true).await.expect("followed");
    assert_eq!(server.take(), [""; 0]);
    let nobodys: PodcastId = "elsewhere:show".parse().expect("an id");
    assert!(source.set_subscribed(&nobodys, true).await.is_err());

    // How far an episode got: lazily while it plays, at once when it
    // is left, and no place at all once it was heard to its end.
    let ids: Vec<TrackId> = first
        .episodes(&id)
        .await
        .into_iter()
        .map(|it| it.track.id)
        .collect();
    let at = Duration::from_secs;
    assert_eq!(source.resume_at(&ids[0]).await.expect("an answer"), None);
    let heard = |heard| source.note_position(&ids[0], heard);
    heard(Listened::SoFar(at(60))).await.expect("noted");
    heard(Listened::SoFar(at(75))).await.expect("noted");
    let written = std::fs::read_to_string(folder.file("marks.json")).expect("it is there");
    assert!(
        written.contains("\"seconds\":60") && !written.contains("\"seconds\":75"),
        "{written}"
    );
    heard(Listened::LeftAt(at(90))).await.expect("noted");
    let written = std::fs::read_to_string(folder.file("marks.json")).expect("it is there");
    assert!(written.contains("\"seconds\":90"), "{written}");
    let place = source.resume_at(&ids[0]).await.expect("an answer");
    assert_eq!(place, Some(at(90)));
    let left = Listened::LeftAt(at(30));
    source.note_position(&ids[1], left).await.expect("noted");
    let ended = Listened::ToTheEnd;
    source.note_position(&ids[1], ended).await.expect("noted");
    assert_eq!(source.resume_at(&ids[1]).await.expect("an answer"), None);
    assert!(first.is_played(&ids[1]).await);
    // A track that is none of its own has no place, and asks nothing.
    let foreign: TrackId = "elsewhere:track".parse().expect("an id");
    assert_eq!(source.resume_at(&foreign).await.expect("an answer"), None);
    drop(first);

    let second = provider(&folder);
    let source: &dyn Provider = &second;
    let place = source.resume_at(&ids[0]).await.expect("an answer");
    assert_eq!(place, Some(at(90)));

    // A list of shows is followed without a request to any of them.
    server.take();
    let list = format!(
        "<opml><body><outline text='Known' xmlUrl='{}'/>\
         <outline text='New' xmlUrl='{}'/></body></opml>",
        server.at("/feed"),
        server.at("/other")
    );
    let imported = source.import_subscriptions(list.as_bytes()).await;
    let imported = imported.expect("a list");
    assert_eq!(
        (imported.added, imported.already, imported.left_out),
        (1, 1, 0)
    );
    assert_eq!(second.subscriptions().await.len(), 2);
    assert_eq!(server.take(), [""; 0]);
    let error = source.import_subscriptions(b"<html></html>").await;
    let error = error.expect_err("no list");
    assert!(
        error.to_string().contains("not a list of podcasts"),
        "{error}"
    );
}

#[tokio::test]
async fn a_show_whose_episode_is_in_use_is_not_forgotten_for_others_looked_at() {
    let (server, folder) = (Server::start().await, Scratch::new());
    let provider = provider(&folder);
    let mut first = Vec::new();
    for number in 0..MOST_LOOKED_AT + 3 {
        let path = format!("/{number}");
        server.put(&path, Has::body(show(&format!("Show {number}"), 1..=1)));
        let podcast = provider.found(&server.at(&path)).await.expect("a show");
        if number < 4 {
            let episodes = provider.episodes(&podcast.id).await;
            first.push(episodes[0].track.id.clone());
        }
        // Played, noted and looked up while the others are opened.
        if number >= 4 {
            provider.audio(&first[0]).await.expect("it plays");
            let heard = Listened::SoFar(Duration::from_secs(5));
            provider.note_position(&first[1], heard).await.expect("ok");
            provider.track(&first[2]).await.expect("it is known");
        }
    }
    for used in &first[..3] {
        provider.audio(used).await.expect("it plays");
    }
    assert!(provider.audio(&first[3]).await.is_err(), "it went instead");
}

#[tokio::test]
async fn a_first_look_that_is_let_go_of_leaves_the_folder_to_the_next() {
    let folder = Scratch::new();
    std::fs::create_dir_all(folder.path()).expect("a folder");
    // Reading this waits until something is written to it.
    let list = folder.file("subscriptions.json");
    let made = std::process::Command::new("mkfifo").arg(&list).status();
    assert!(made.expect("mkfifo runs").success());
    let provider = provider(&folder);
    let let_go = tokio::time::timeout(Duration::from_millis(100), provider.refresh()).await;
    assert!(let_go.is_err(), "it waits for the folder");

    let next = async {
        tokio::time::timeout(Duration::from_secs(10), provider.inner.kept())
            .await
            .expect("the folder is read")
            .store
            .takes_changes()
    };
    let write = async {
        // Time enough for the next to begin afresh, if it does.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let text = r#"{"version": 1, "shows": []}"#;
        let written = spawn_blocking(move || std::fs::write(list, text)).await;
        written.expect("it ends").expect("written");
    };
    let (taken, ()) = tokio::join!(next, write);
    assert_eq!(taken, Ok(()));
}

#[test]
fn only_so_many_marks_are_kept() {
    let mut state = State::default();
    for number in 0..MOST_MARKS {
        let mark = Mark {
            at: i64::try_from(number).expect("a small number"),
            ..Mark::default()
        };
        state.marks.insert(format!("{number}"), mark);
    }
    state.mark("new", |mark| mark.played = true);
    assert_eq!(state.marks.len(), MOST_MARKS);
    assert!(state.marks.contains_key("new") && !state.marks.contains_key("0"));
}

#[tokio::test]
async fn a_second_azmusic_reads_and_changes_nothing() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    server.put("/tide", Has::body(show("Tide Table", 1..=2)));
    let first = provider(&folder);
    let id = first.follow(&server.at("/feed")).await;
    let before = std::fs::read(folder.file("subscriptions.json")).expect("it is there");

    let second = provider(&folder);
    assert_eq!(second.subscriptions().await.len(), 1);
    let other = second.found(&server.at("/tide")).await.expect("a show");
    for refused in [
        second.subscribe(&other.id).await,
        second.unsubscribe(&id).await,
    ] {
        let words = refused.expect_err("not here").to_string();
        assert!(words.contains("Another azmusic"), "{words}");
    }
    let episode = second.episodes(&id).await[0].track.id.clone();
    second
        .set_played(&episode, true)
        .await
        .expect("for this run");
    second.let_time_pass().await;
    second.refresh().await;
    let after = std::fs::read(folder.file("subscriptions.json")).expect("it is there");
    assert_eq!(before, after);
    assert!(!folder.file("marks.json").exists());
    // It goes on where the first left off.
    drop(first);
    drop(second);
    assert!(provider(&folder).unsubscribe(&id).await.is_ok());
}

#[tokio::test]
async fn a_list_that_cannot_be_understood_is_put_aside() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    std::fs::create_dir_all(folder.path()).expect("a folder");
    let newer = r#"{"version": 99, "shows": []}"#;
    for (number, text) in ["{ \"version\": 1, \"shows\": [", newer].iter().enumerate() {
        std::fs::write(folder.file("subscriptions.json"), text).expect("written");
        let provider = provider(&folder);
        assert_eq!(provider.subscriptions().await, []);
        provider.follow(&server.at("/feed")).await;
        let aside = match number {
            0 => "subscriptions.json.unreadable".to_owned(),
            n => format!("subscriptions.json.unreadable.{n}"),
        };
        let kept = std::fs::read_to_string(folder.file(&aside)).expect("it was kept");
        assert_eq!(kept, *text);
    }
}

#[tokio::test]
async fn a_list_of_an_older_azmusic_is_filled_in_and_a_forged_one_is_not_followed() {
    let folder = Scratch::new();
    std::fs::create_dir_all(folder.path().join("shows")).expect("a folder");
    let id = "0123456789abcdef0123456789abcdef";
    let list = format!(
        r#"{{"version": 1, "something": true, "shows": [
            {{"id": "{id}", "address": "https://lamp.example/feed"}},
            {{"id": "{id}", "address": "https://twice.example/feed"}},
            {{"id": "../../marks", "address": "https://lamp.example/feed"}},
            {{"id": "11111111111111111111111111111111", "address": "file:///etc/passwd"}}]}}"#
    );
    std::fs::write(folder.file("subscriptions.json"), list).expect("written");
    let episode = "fedcba9876543210fedcba9876543210";
    let show = format!(
        r#"{{"title": "The Lamp", "episodes": [
            {{"id": "{episode}", "title": "One", "audio": "file:///etc/passwd"}},
            {{"id": "../x", "title": "Two", "audio": "https://lamp.example/2.mp3"}}]}}"#
    );
    std::fs::write(folder.file(&format!("shows/{id}.json")), show).expect("written");
    let left = "22222222222222222222222222222222.json";
    std::fs::write(folder.file(&format!("shows/{left}")), "{}").expect("written");
    std::fs::write(folder.file("shows/notes.txt"), "mine").expect("written");
    let provider = provider(&folder);
    let shows = provider.subscriptions().await;
    assert_eq!(shows.len(), 1);
    assert_eq!(
        (shows[0].podcast.title.as_str(), shows[0].episodes),
        ("The Lamp", 1)
    );
    let track: TrackId = format!("podcasts:{episode}").parse().expect("an id");
    let played = provider.audio(&track).await;
    assert!(matches!(played, Err(ProviderError::Unplayable(_))));
    let names = folder.names();
    assert!(!names.contains(&left.to_owned()), "{names:?}");
    assert!(names.contains(&"notes.txt".to_owned()), "{names:?}");
}

#[tokio::test]
async fn a_folder_that_cannot_be_used_refuses_changes_in_words() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    std::fs::write(folder.path(), "a file, not a folder").expect("written");
    let provider = provider(&folder);
    let podcast = provider.found(&server.at("/feed")).await.expect("a show");
    let error = provider.subscribe(&podcast.id).await.expect_err("refused");
    assert!(error.to_string().contains("folder"), "{error}");
    assert!(!provider.is_subscribed(&podcast.id).await);
    std::fs::remove_file(folder.path()).expect("it goes");
}

#[tokio::test]
async fn the_folder_is_for_the_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/feed", Has::body(show("The Lamp", 1..=2)));
    let provider = provider(&folder);
    let id = provider.follow(&server.at("/feed")).await;
    let show = format!("shows/{}.json", id.raw());
    for (name, wanted) in [
        ("", 0o700),
        ("shows", 0o700),
        ("subscriptions.json", 0o600),
        (show.as_str(), 0o600),
    ] {
        let found = std::fs::metadata(folder.file(name)).expect("it is there");
        assert_eq!(found.permissions().mode() & 0o777, wanted, "{name}");
    }
    let names = folder.names();
    assert!(
        !names.iter().any(|name| name.contains(".part")),
        "{names:?}"
    );
}

#[tokio::test]
async fn a_link_to_a_feed_opens_the_show_when_it_is_looked_at() {
    let folder = Scratch::new();
    let provider = provider(&folder);
    let Some(LinkTarget::Podcast(id)) = provider.link_target("feed://lamp.invalid/show") else {
        panic!("a feed's own scheme is a link to a show");
    };
    assert!(!folder.path().exists(), "a link alone does nothing");
    // It is asked for now, and there is no such host.
    let error = provider.podcast(&id).await.expect_err("no such host");
    assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
    for link in [
        "https://music.example/watch?v=1",
        "https://lamp.example/",
        "file:///etc/passwd",
        "lamp",
    ] {
        assert_eq!(provider.link_target(link), None, "{link}");
    }
}

#[tokio::test]
async fn a_link_that_leads_on_is_asked_once() {
    let (server, folder) = (Server::start().await, Scratch::new());
    server.put("/old", Has::redirect(301, "/new"));
    server.put("/new", Has::body(show("The Lamp", 1..=2)));
    let provider = provider(&folder);
    // Links never lead to this computer, so this one is put in by hand.
    let old = Url::parse(&server.at("/old")).expect("an address");
    let raw = address::show_id(&old);
    lock(&provider.inner.linked).push_front((raw.clone(), vec![old]));
    let id = PodcastId::new(provider.id.clone(), raw).expect("an id");
    for _ in 0..2 {
        let (podcast, episodes) = provider.podcast(&id).await.expect("the show");
        assert_ne!(podcast.id, id, "the show has the id of where it is");
        assert_eq!(episodes.len(), 2);
    }
    assert_eq!(server.paths(), ["/old", "/new"]);
}

/// Everything the crate logs in this program, whichever test it is for.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        lock(&self.0).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn an_address_is_in_no_log_line_no_error_and_no_id() {
    const SECRET: &str = "hunter2";
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // For the whole program, since much is done on other threads.
    tracing::subscriber::set_global_default(subscriber).expect("no other test sets one");

    let (server, folder) = (Server::start().await, Scratch::new());
    let path = format!("/feed/{SECRET}?token={SECRET}");
    let address = server.at(&path);
    let provider = provider(&folder);
    let mut said = String::new();
    server.put(&path, Has::body(show("The Lamp", 1..=2)));
    let id = provider.follow(&address).await;
    let _ = write!(said, "{id} {provider:?}");
    let _ = write!(said, "{:?}", provider.episodes(&id).await);
    let list = provider.subscriptions().await;
    let _ = write!(said, "{list:?} {:?}", provider.home().await);
    let broken = "<rss><channel><title>x</title><!bad>";
    for has in [
        Has::status(404),
        Has::status(500),
        Has::redirect(302, &format!("ftp://{SECRET}/")),
        Has::redirect(302, &path),
        Has::body(broken),
        Has::body("").after(NEVER),
    ] {
        server.put(&path, has);
        provider.let_time_pass().await;
        provider.refresh().await;
        let _ = write!(said, "{:?}", provider.subscriptions().await);
        let fresh = Scratch::new();
        let error = self::provider(&fresh).found(&address).await.err();
        let _ = write!(said, "{error:?}");
    }
    let refused = format!("https://robin:{SECRET}@lamp.example/feed");
    let _ = write!(said, "{:?}", provider.found(&refused).await.err());
    let nobody = format!("http://127.0.0.1:1/{SECRET}");
    let _ = write!(said, "{:?}", provider.found(&nobody).await.err());
    drop(provider);
    let text = format!("{{\"version\": 1, \"shows\": \"{address}\"}}");
    std::fs::write(folder.file("subscriptions.json"), text).expect("written");
    let _ = write!(said, "{:?}", self::provider(&folder).subscriptions().await);
    assert!(!said.contains(SECRET), "{said}");

    let log = String::from_utf8_lossy(&lock(&log.0)).into_owned();
    assert!(log.contains("put aside"), "the log is caught: {log}");
    for line in log.lines() {
        assert!(!line.contains(SECRET), "{line}");
    }
}
