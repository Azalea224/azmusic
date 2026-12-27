// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of following podcasts, and of going on in an episode where it
//! was left ([`Capability::Subscriptions`], [`Capability::Positions`]).

use std::sync::atomic::{AtomicU32, Ordering};

use azmusic_provider::Listened;

use super::*;

/// The made-up service, whose episodes go on from where they were left,
/// with a core around it.
struct Shelf {
    fx: Fixture,
    fake: FakeProvider,
    /// The podcast's episodes, the newest first.
    episodes: Vec<Track>,
    show: PodcastId,
}

impl Shelf {
    async fn new() -> Self {
        Self::of(FakeProvider::new()).await
    }

    async fn of(fake: FakeProvider) -> Self {
        let tracks = fake.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new(
            [Arc::new(fake.clone()) as Arc<dyn Provider>],
            engine.clone(),
        );
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        let show: PodcastId = "fake:pc1".parse().expect("an id");
        let (_, episodes) = fake.podcast(&show).await.expect("the podcast");
        Self {
            fx: Fixture {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            },
            fake,
            episodes: episodes.into_iter().map(|episode| episode.track).collect(),
            show,
        }
    }

    /// Plays these tracks from the first, and lets everything that
    /// follows from that happen.
    async fn play(&mut self, tracks: &[Track]) {
        let tracks = tracks.to_vec();
        self.fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        self.fx.settle().await;
    }

    /// The engine says the track is this many seconds in.
    async fn at(&mut self, seconds: u64) {
        let position = AudioEvent::Position(Duration::from_secs(seconds));
        self.fx.app.on_audio_event(position).await;
    }

    /// Everything the source was told of places so far, by the tracks'
    /// own ids.
    async fn told(&mut self) -> Vec<(String, Listened)> {
        self.fx.settle().await;
        let noted = self.fake.noted();
        noted
            .into_iter()
            .map(|(track, heard)| (track.raw().to_owned(), heard))
            .collect()
    }

    /// Makes as though an episode had been left this far in, in an
    /// earlier run.
    async fn left_before(&self, episode: usize, seconds: u64) {
        let left = Listened::LeftAt(Duration::from_secs(seconds));
        self.fake
            .note_position(&self.episodes[episode].id, left)
            .await
            .expect("it is noted");
    }

    fn position(&self) -> u64 {
        self.fx.app.snapshot().position.as_secs()
    }
}

fn left(track: &str, seconds: u64) -> (String, Listened) {
    let place = Duration::from_secs(seconds);
    (track.to_owned(), Listened::LeftAt(place))
}

fn so_far(track: &str, seconds: u64) -> (String, Listened) {
    let place = Duration::from_secs(seconds);
    (track.to_owned(), Listened::SoFar(place))
}

fn ended(track: &str) -> (String, Listened) {
    (track.to_owned(), Listened::ToTheEnd)
}

#[tokio::test]
async fn an_episode_goes_on_from_where_it_was_left() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    assert_eq!(shelf.fake.resumes_asked(), [episode[0].id.clone()]);
    // The engine was sent there, and that is where the window shows it.
    assert_eq!(shelf.position(), 300);
    assert_eq!(shelf.fx.app.snapshot().status, PlayerStatus::Playing);
    // Nothing was told for having gone there.
    assert_eq!(shelf.told().await.len(), 1, "only what the test noted");

    // One that was never begun plays from its start.
    let other = shelf.episodes[1..2].to_vec();
    shelf.play(&other).await;
    assert_eq!(shelf.position(), 0);
}

#[tokio::test]
async fn the_place_is_asked_beside_the_load_and_used_when_the_track_plays() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let tracks = shelf.episodes[..1].to_vec();
    // The source has answered before the engine is heard to play.
    let play = Command::PlayTracks { tracks, start: 0 };
    shelf.fx.app.dispatch(play).await.expect("it loads");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert_eq!(shelf.fx.app.snapshot().status, PlayerStatus::Loading);
    assert_eq!(shelf.position(), 0);
    shelf.fx.pump().await;
    assert_eq!(shelf.position(), 300);
}

#[tokio::test]
async fn a_place_near_the_end_or_past_it_is_no_place() {
    let mut shelf = Shelf::new().await;
    // The newest episode is forty-four minutes long.
    shelf.left_before(0, 44 * 60 - 10).await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    assert_eq!(shelf.position(), 0);
}

#[tokio::test]
async fn a_pause_a_stop_and_another_track_note_the_place() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    let song = shelf.fx.tracks[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(120).await;
    assert_eq!(shelf.told().await, [], "nothing while it has just begun");

    shelf.fx.send(Command::Pause).await;
    assert_eq!(shelf.told().await, [left("e6", 120)]);
    shelf.fx.send(Command::Play).await;
    shelf.at(200).await;
    shelf.fx.send(Command::Stop).await;
    assert_eq!(shelf.told().await[1..], [left("e6", 200)]);

    // Played again it goes on from there, and something else played
    // over it leaves it where it then is.
    shelf.play(&episode).await;
    assert_eq!(shelf.position(), 200);
    shelf.at(260).await;
    shelf.play(&song).await;
    assert_eq!(shelf.told().await[2..], [left("e6", 260)]);
    assert_eq!(shelf.position(), 0);

    // A song has no place at the made-up service, and is told of as
    // any track of a source that keeps places is.
    shelf.at(30).await;
    shelf.play(&episode).await;
    assert_eq!(shelf.told().await[3..], [left("t1", 30)]);
    assert_eq!(shelf.position(), 260);
}

#[tokio::test]
async fn a_load_that_is_replaced_before_it_plays_notes_nothing() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let episode = shelf.episodes[..1].to_vec();
    let song = shelf.fx.tracks[..1].to_vec();
    // Nothing the engine says of the episode is heard before the song
    // is asked for.
    let app = shelf.fx.app.clone();
    let play = |tracks: Vec<Track>| Command::PlayTracks { tracks, start: 0 };
    app.dispatch(play(episode.clone())).await.expect("it loads");
    app.dispatch(play(song)).await.expect("it loads");
    shelf.fx.settle().await;
    assert_eq!(shelf.fx.playing().as_deref(), Some("t1"));
    assert_eq!(shelf.told().await.len(), 1, "only what the test noted");

    // Nor does one whose stream is still being found.
    let (mut fx, gate) = Fixture::awkward(Some(0), false);
    let slow = fx.tracks[..1].to_vec();
    let app = fx.app.clone();
    let loading = tokio::spawn(async move { app.dispatch(play(slow)).await });
    fx.settle().await;
    fx.send(Command::Stop).await;
    gate.notify_one();
    loading.await.expect("no panic").expect("dropped quietly");
    fx.settle().await;
    let state = fx.app.lock();
    assert!(state.listening.is_none());
}

#[tokio::test]
async fn the_place_is_noted_every_quarter_of_a_minute_while_it_plays() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    tokio::time::pause();
    shelf.at(10).await;
    assert_eq!(shelf.told().await, []);
    tokio::time::advance(Duration::from_secs(15)).await;
    shelf.at(25).await;
    shelf.at(26).await;
    assert_eq!(shelf.told().await, [so_far("e6", 25)]);
    tokio::time::advance(Duration::from_secs(14)).await;
    shelf.at(39).await;
    assert_eq!(shelf.told().await.len(), 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    shelf.at(40).await;
    assert_eq!(shelf.told().await[1..], [so_far("e6", 40)]);

    // Paused, it is where it was left, however long that lasts.
    shelf.fx.send(Command::Pause).await;
    tokio::time::advance(Duration::from_secs(60)).await;
    shelf.at(40).await;
    assert_eq!(shelf.told().await[2..], [left("e6", 40)]);
}

#[tokio::test]
async fn an_episode_heard_to_its_end_begins_again_the_next_time() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(44 * 60 - 1).await;
    shelf.fx.engine.finish();
    shelf.fx.pump().await;
    assert_eq!(shelf.told().await[1..], [ended("e6")]);
    assert!(shelf.fake.heard_out(&episode[0].id));
    shelf.play(&episode).await;
    assert_eq!(shelf.position(), 0);
}

#[tokio::test]
async fn a_stream_that_breaks_off_is_left_where_it_broke() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(600).await;
    // The engine says of a stream that broke off that it ended.
    shelf.fx.engine.finish();
    shelf.fx.pump().await;
    assert_eq!(shelf.told().await, [left("e6", 600)]);
    assert!(!shelf.fake.heard_out(&episode[0].id));
}

#[tokio::test]
async fn an_episode_the_engine_goes_on_to_by_itself_is_sent_to_its_place() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(1, 500).await;
    let two = shelf.episodes[..2].to_vec();
    shelf.play(&two).await;
    assert_eq!(
        shelf.fx.engine.queued_url().as_deref(),
        Some("fake://e5"),
        "the next episode is handed over ahead of time"
    );
    shelf.at(44 * 60 - 1).await;
    shelf.fx.engine.finish();
    shelf.fx.pump().await;
    assert_eq!(shelf.fx.playing().as_deref(), Some("e5"));
    assert_eq!(shelf.told().await[1..], [ended("e6")]);
    assert_eq!(shelf.position(), 500);
    // And is told of from there on.
    shelf.at(520).await;
    shelf.fx.send(Command::Pause).await;
    assert_eq!(shelf.told().await[2..], [left("e5", 520)]);
}

#[tokio::test]
async fn where_to_go_on_from_is_asked_after_the_place_was_told() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(100).await;
    // Loaded again in the same breath as it is left.
    shelf.play(&episode).await;
    assert_eq!(shelf.told().await, [left("e6", 100)]);
    assert_eq!(shelf.position(), 100);
}

#[tokio::test]
async fn a_place_the_user_picks_is_not_gone_back_from() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let tracks = shelf.episodes[..1].to_vec();
    // The source has answered, and the engine is not yet heard to play.
    let play = Command::PlayTracks { tracks, start: 0 };
    shelf.fx.app.dispatch(play).await.expect("it loads");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    let seek = Command::Seek(Duration::from_secs(40));
    shelf.fx.app.dispatch(seek).await.expect("it seeks");
    shelf.fx.pump().await;
    assert_eq!(shelf.position(), 40);
}

#[tokio::test]
async fn a_place_picked_before_the_source_has_answered_is_kept_too() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let tracks = shelf.episodes[..1].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    shelf.fx.app.dispatch(play).await.expect("it loads");
    // In the same breath: the source has not been asked yet.
    assert!(shelf.fake.resumes_asked().is_empty());
    let seek = Command::Seek(Duration::from_secs(40));
    shelf.fx.app.dispatch(seek).await.expect("it seeks");
    shelf.fx.settle().await;
    assert_eq!(shelf.fake.resumes_asked().len(), 1);
    assert_eq!(shelf.position(), 40);
    // And it is noted from there on, as any place is.
    shelf.at(55).await;
    shelf.fx.send(Command::Pause).await;
    assert_eq!(shelf.told().await.last(), Some(&left("e6", 55)));
}

#[tokio::test]
async fn an_episode_that_cannot_be_sent_to_its_place_is_noted_where_it_is() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let tracks = shelf.episodes[..1].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    shelf.fx.app.dispatch(play).await.expect("it loads");
    // The server sends the file from its start whatever is asked for:
    // the engine is sent to the place and never says that it is there.
    for _ in 0..4 {
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        while let Ok(event) = shelf.fx.audio.try_recv() {
            if !matches!(event, AudioEvent::Position(_)) {
                shelf.fx.app.on_audio_event(event).await;
            }
        }
    }
    assert_eq!(shelf.fx.app.snapshot().status, PlayerStatus::Playing);
    shelf.at(1).await;
    shelf.at(3).await;
    shelf
        .fx
        .app
        .on_audio_event(AudioEvent::State(EngineState::Paused))
        .await;
    assert_eq!(shelf.told().await.len(), 1, "still taken to be on its way");
    shelf
        .fx
        .app
        .on_audio_event(AudioEvent::State(EngineState::Playing))
        .await;
    // It plays on from there, so there is where it is.
    shelf.at(7).await;
    shelf.at(20).await;
    shelf
        .fx
        .app
        .on_audio_event(AudioEvent::State(EngineState::Paused))
        .await;
    assert_eq!(shelf.told().await.last(), Some(&left("e6", 20)));
}

#[tokio::test]
async fn a_place_told_at_a_pause_is_not_told_again_as_azmusic_closes() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(250).await;
    shelf.fx.send(Command::Pause).await;
    assert_eq!(shelf.told().await, [left("e6", 250)]);
    shelf.fx.app.shut_down().await;
    assert_eq!(shelf.fake.noted().len(), 1);

    // One that moved after the pause is told where it is.
    let mut shelf = Shelf::new().await;
    shelf.play(&episode).await;
    shelf.at(250).await;
    shelf.fx.send(Command::Pause).await;
    shelf.fx.send(Command::Play).await;
    shelf.at(260).await;
    shelf.fx.app.shut_down().await;
    assert_eq!(shelf.told().await, [left("e6", 250), left("e6", 260)]);
}

#[tokio::test]
async fn closing_notes_the_place_and_nothing_is_told_after() {
    let mut shelf = Shelf::new().await;
    let episode = shelf.episodes[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(250).await;
    shelf.fx.app.shut_down().await;
    // Told by the time closing is over: the sources are ended next.
    assert_eq!(shelf.fake.noted().len(), 1);
    assert_eq!(shelf.told().await, [left("e6", 250)]);

    // Whatever the engine goes on to say, and whatever is asked.
    shelf.at(300).await;
    shelf.fx.send(Command::Pause).await;
    shelf.fx.engine.finish();
    shelf.fx.pump().await;
    shelf.play(&episode).await;
    assert_eq!(shelf.told().await.len(), 1);
    assert_eq!(shelf.fake.resumes_asked().len(), 1);
}

#[tokio::test]
async fn a_source_that_keeps_no_places_is_asked_and_told_nothing() {
    let fake = FakeProvider::new().without(Capability::Positions);
    let mut shelf = Shelf::of(fake).await;
    let episode = shelf.episodes[..1].to_vec();
    let song = shelf.fx.tracks[..1].to_vec();
    shelf.play(&episode).await;
    shelf.at(120).await;
    shelf.fx.send(Command::Pause).await;
    shelf.fx.send(Command::Play).await;
    shelf.play(&song).await;
    shelf.fx.engine.finish();
    shelf.fx.pump().await;
    shelf.play(&episode).await;
    shelf.fx.send(Command::Stop).await;
    shelf.fx.app.shut_down().await;
    assert_eq!(shelf.told().await, []);
    assert_eq!(shelf.fake.resumes_asked(), []);
    // And no task was started to speak to it.
    let state = shelf.fx.app.lock();
    assert!(state.places.is_none() && state.listening.is_none());
}

#[tokio::test]
async fn a_broadcast_has_no_place() {
    let mut shelf = Shelf::new().await;
    shelf.left_before(0, 300).await;
    let tracks = shelf.episodes[..1].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    shelf.fx.app.dispatch(play).await.expect("it loads");
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    // As though what was loaded were a station.
    shelf.fx.app.lock().live = true;
    shelf.fx.pump().await;
    assert!(shelf.fx.app.lock().listening.is_none());
    assert_eq!(shelf.position(), 0);
    shelf.at(90).await;
    shelf.fx.send(Command::Stop).await;
    assert_eq!(shelf.told().await.len(), 1, "only what the test noted");
}

#[tokio::test]
async fn a_podcast_is_followed_and_let_go_of() {
    let mut shelf = Shelf::new().await;
    let show = shelf.show.clone();
    let provider = show.provider().clone();
    let follow = |on: bool| Command::SetSubscribed {
        podcast: show.clone(),
        on,
    };
    assert!(shelf.fx.app.can(&provider, Capability::Subscriptions));

    // The made-up service wants an account for it: the failure is told
    // to the window, and nothing is said to have changed.
    let mut events = shelf.fx.app.subscribe();
    let refused = shelf.fx.app.dispatch(follow(true)).await;
    assert!(matches!(
        refused,
        Err(CoreError::Provider(ProviderError::AuthRequired))
    ));
    assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
    assert!(events.try_recv().is_err());

    shelf
        .fx
        .send(Command::SignIn {
            provider: provider.clone(),
            credentials: FakeProvider::credentials(),
        })
        .await;
    let mut events = shelf.fx.app.subscribe();
    for on in [true, false] {
        shelf.fx.send(follow(on)).await;
        let heard = Event::SubscriptionChanged {
            podcast: show.clone(),
            on,
        };
        assert_eq!(events.try_recv(), Ok(heard));
        let (podcast, _) = shelf.fx.app.podcast(&show).await.expect("it opens");
        assert_eq!(podcast.subscribed, on);
        let listed = shelf.fx.app.library(&provider, LibrarySection::Podcasts);
        assert_eq!(listed.await.expect("a list").len(), usize::from(on));
    }

    // A podcast of a source there is none of is an error for whoever
    // asked.
    let nobodys = Command::SetSubscribed {
        podcast: "nobody:pc1".parse().expect("an id"),
        on: true,
    };
    assert!(matches!(
        shelf.fx.app.dispatch(nobodys).await,
        Err(CoreError::UnknownProvider(_))
    ));
}

/// A file of a test's own, gone when the test is.
struct ListFile(PathBuf);

impl ListFile {
    fn holding(contents: &[u8]) -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("azmusic-core-list-{}-{made}.opml", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, contents).expect("it is written");
        Self(path)
    }
}

impl Drop for ListFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tokio::test]
async fn a_list_of_shows_is_read_from_a_file_and_handed_to_the_source() {
    let mut shelf = Shelf::new().await;
    let provider = shelf.show.provider().clone();
    let import = |file: &Path| Command::ImportSubscriptions {
        provider: provider.clone(),
        file: file.to_owned(),
    };
    shelf
        .fx
        .send(Command::SignIn {
            provider: provider.clone(),
            credentials: FakeProvider::credentials(),
        })
        .await;
    let list = ListFile::holding(
        b"<opml version=\"2.0\"><body>\
          <outline text=\"A show\" xmlUrl=\"https://a.example/feed\"/>\
          <outline text=\"Another\" xmlUrl=\"https://b.example/feed\"/>\
          </body></opml>",
    );
    let mut events = shelf.fx.app.subscribe();
    shelf.fx.send(import(&list.0)).await;
    let Ok(Event::SubscriptionsImported { imported, .. }) = events.try_recv() else {
        panic!("how it went is told");
    };
    assert_eq!((imported.added, imported.left_out), (1, 1));
    let listed = shelf.fx.app.library(&provider, LibrarySection::Podcasts);
    assert_eq!(listed.await.expect("a list").len(), 1);

    // What cannot be read, is too long to be a list, or is none, is
    // said in words and follows nothing.
    let no_list = ListFile::holding(b"<html>Not a list</html>");
    let too_long = ListFile::holding(&vec![b' '; 2 * 1024 * 1024 + 1]);
    let folder = std::env::temp_dir();
    let missing = folder.join("azmusic-core-no-such-list.opml");
    for (file, why) in [
        (no_list.0.as_path(), "not a list of podcasts"),
        (too_long.0.as_path(), "too big"),
        (folder.as_path(), "could not be read"),
        (missing.as_path(), "could not be read"),
    ] {
        let _ = shelf.fx.app.dispatch(import(file)).await;
        match events.try_recv() {
            Ok(Event::Error(said)) => assert!(said.contains(why), "{said}"),
            other => panic!("{why}: {other:?}"),
        }
        assert!(events.try_recv().is_err(), "{why}");
    }
}

#[tokio::test]
async fn what_the_search_field_says_is_the_sources_own() {
    struct Hinting(FakeProvider);

    #[async_trait::async_trait]
    impl Provider for Hinting {
        fn id(&self) -> &ProviderId {
            self.0.id()
        }

        fn display_name(&self) -> &str {
            "Hinting"
        }

        fn capabilities(&self) -> azmusic_provider::Capabilities {
            self.0.capabilities()
        }

        async fn playback(
            &self,
            track: &TrackId,
            options: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            self.0.playback(track, options).await
        }

        fn search_hint(&self) -> Option<String> {
            Some("Paste an address".into())
        }
    }

    let provider = Hinting(FakeProvider::new());
    let id = provider.id().clone();
    let engine = Arc::new(NullEngine::new());
    let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine);
    assert_eq!(app.search_hint(&id).as_deref(), Some("Paste an address"));
    let fx = Fixture::new();
    assert_eq!(fx.app.search_hint(&id), None);
    let nobody = ProviderId::new("nobody").expect("an id");
    assert_eq!(fx.app.search_hint(&nobody), None);
}
