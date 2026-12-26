// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of tracks that play in their provider's own player
//! ([`Playback::Session`]), alone and in one queue with tracks the engine
//! plays.

use azmusic_provider::testkit::FakePlayer;

use super::*;

/// A service whose tracks play in a player of its own. It has the made-up
/// service's tracks under an id of its own.
struct Elsewhere {
    id: ProviderId,
    player: FakePlayer,
    /// The tracks it was asked to play, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// Finding this track waits for `gate`.
    slow: Option<&'static str>,
    gate: Arc<tokio::sync::Notify>,
    /// Whether it says that it plays in a player of its own.
    honest: bool,
}

#[async_trait::async_trait]
impl Provider for Elsewhere {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Elsewhere"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        self.honest
            .then_some(Capability::OwnPlayer)
            .into_iter()
            .collect()
    }

    async fn playback(
        &self,
        track: &TrackId,
        _options: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        self.asked
            .lock()
            .expect("not poisoned")
            .push(track.raw().to_owned());
        if self.slow == Some(track.raw()) {
            self.gate.notified().await;
        }
        Ok(Playback::Session(self.player.session(track)))
    }
}

struct Two {
    fx: Fixture,
    player: FakePlayer,
    /// What the service with its own player was asked to play.
    asked: Arc<Mutex<Vec<String>>>,
    gate: Arc<tokio::sync::Notify>,
}

impl Two {
    fn new() -> Self {
        Self::with(None, true)
    }

    fn with(slow: Option<&'static str>, honest: bool) -> Self {
        let player = FakePlayer::new();
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let gate = Arc::new(tokio::sync::Notify::new());
        let elsewhere = Elsewhere {
            id: ProviderId::new("elsewhere").expect("a valid id"),
            player: player.clone(),
            asked: asked.clone(),
            slow,
            gate: gate.clone(),
            honest,
        };
        let fake = FakeProvider::new();
        let tracks = fake.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new(
            [
                Arc::new(fake) as Arc<dyn Provider>,
                Arc::new(elsewhere) as Arc<dyn Provider>,
            ],
            engine.clone(),
        );
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        settings.playback.volume = 0.5;
        app.restore(settings);
        Self {
            fx: Fixture {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            },
            player,
            asked,
            gate,
        }
    }

    /// The track at `index`, as the engine plays it.
    fn here(&self, index: usize) -> Track {
        self.fx.tracks[index].clone()
    }

    /// The same track from the service with a player of its own.
    fn elsewhere(&self, index: usize) -> Track {
        let mut track = self.here(index);
        track.id = TrackId::new(
            ProviderId::new("elsewhere").expect("a valid id"),
            track.id.raw(),
        )
        .expect("a valid id");
        track
    }

    async fn play(&mut self, tracks: Vec<Track>) {
        self.send(Command::PlayTracks { tracks, start: 0 }).await;
    }

    async fn send(&mut self, command: Command) {
        self.fx.send(command).await;
        self.fx.settle().await;
    }

    /// Has the player report something, and the core hear it.
    async fn say(&mut self, event: SessionEvent) {
        self.player.say(event);
        self.fx.settle().await;
    }

    fn status(&self) -> PlayerStatus {
        self.fx.app.snapshot().status
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("not poisoned").clone()
    }

    /// What the player was told since last looked, in a few letters each.
    fn told(&self) -> Vec<String> {
        self.player
            .take_commands()
            .into_iter()
            .map(|(track, command)| match command {
                SessionCommand::Play => format!("{track} play"),
                SessionCommand::Pause => format!("{track} pause"),
                SessionCommand::Stop => format!("{track} stop"),
                SessionCommand::Seek(to) => format!("{track} seek {}", to.as_secs()),
                SessionCommand::SetVolume(to) => format!("{track} volume {to}"),
            })
            .collect()
    }
}

/// The failures sent since `events` was last read.
fn errors(events: &mut broadcast::Receiver<Event>) -> Vec<String> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_track_plays_in_its_providers_own_player() {
    let mut two = Two::new();
    two.play(vec![two.elsewhere(0)]).await;
    assert_eq!(two.told(), ["t1 volume 0.5", "t1 play"]);
    assert_eq!(two.status(), PlayerStatus::Playing);
    assert_eq!(two.fx.playing().as_deref(), Some("t1"));
    assert_eq!(two.fx.engine.loaded_url(), None);

    two.say(SessionEvent::Duration(Duration::from_secs(200)))
        .await;
    two.say(SessionEvent::Position(Duration::from_secs(7)))
        .await;
    let snapshot = two.fx.app.snapshot();
    assert_eq!(snapshot.duration, Some(Duration::from_secs(200)));
    assert_eq!(snapshot.position, Duration::from_secs(7));
    two.say(SessionEvent::Buffering).await;
    assert_eq!(two.status(), PlayerStatus::Loading);
    two.say(SessionEvent::Playing).await;
    assert_eq!(two.status(), PlayerStatus::Playing);
    // The user paused it in the player itself.
    two.say(SessionEvent::Paused).await;
    assert_eq!(two.status(), PlayerStatus::Paused);
    assert_eq!(two.told(), [""; 0]);
}

#[tokio::test]
async fn the_controls_reach_the_providers_own_player() {
    let mut two = Two::new();
    two.play(vec![two.elsewhere(0)]).await;
    two.told();

    two.send(Command::TogglePlayPause).await;
    assert_eq!(two.status(), PlayerStatus::Paused);
    two.send(Command::TogglePlayPause).await;
    assert_eq!(two.status(), PlayerStatus::Playing);
    two.send(Command::Pause).await;
    two.send(Command::Play).await;
    two.send(Command::Seek(Duration::from_secs(40))).await;
    assert_eq!(two.fx.app.snapshot().position, Duration::from_secs(40));
    // Past the first seconds of a track, back means its beginning.
    two.send(Command::Previous).await;
    two.send(Command::SetVolume(0.25)).await;
    assert_eq!(
        two.told(),
        [
            "t1 pause",
            "t1 play",
            "t1 pause",
            "t1 play",
            "t1 seek 40",
            "t1 seek 0",
            "t1 volume 0.25"
        ]
    );
    // The engine keeps up, for the next track it plays.
    assert_eq!(two.fx.engine.volume(), 0.25);
}

#[tokio::test]
async fn one_queue_goes_from_the_engine_to_a_providers_player_and_back() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.here(1), two.elsewhere(2)];
    two.play(tracks).await;
    two.told();

    // The next track's stream is found while the player plays, and is not
    // handed to an engine that has nothing loaded for it to follow.
    assert_eq!(two.fx.engine.queued_url(), None);
    two.say(SessionEvent::Finished).await;
    two.fx.settle().await;
    assert_eq!(two.told(), ["t1 stop"]);
    assert_eq!(two.fx.playing().as_deref(), Some("t2"));
    assert_eq!(two.fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(two.status(), PlayerStatus::Playing);

    two.fx.engine.finish();
    two.fx.pump().await;
    two.fx.settle().await;
    assert_eq!(two.told(), ["t3 volume 0.5", "t3 play"]);
    assert_eq!(two.fx.playing().as_deref(), Some("t3"));
    assert_eq!(two.fx.engine.loaded_url(), None);
    assert_eq!(two.status(), PlayerStatus::Playing);

    // And after the last one there is silence.
    let mut events = two.fx.app.subscribe();
    two.say(SessionEvent::Finished).await;
    assert_eq!(two.told(), ["t3 stop"]);
    assert_eq!(two.status(), PlayerStatus::Stopped);
    let last = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Player(snapshot) => Some(snapshot.status),
            _ => None,
        })
        .last();
    assert_eq!(last, Some(PlayerStatus::Stopped), "listeners are told");
}

#[tokio::test]
async fn a_providers_player_has_no_speed_but_the_normal_one() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.here(1)];
    two.play(tracks).await;
    two.send(Command::SetSpeed(1.5)).await;
    let how = |two: &Two| {
        let snapshot = two.fx.app.snapshot();
        (snapshot.own_player, snapshot.speed)
    };
    // What is told is how fast it plays, whatever was asked for.
    assert_eq!(how(&two), (true, 1.0));
    two.say(SessionEvent::Finished).await;
    two.fx.settle().await;
    assert_eq!(two.fx.playing().as_deref(), Some("t2"));
    assert_eq!(how(&two), (false, 1.5));
    two.send(Command::Stop).await;
    assert_eq!(how(&two), (false, 1.5));
}

#[tokio::test]
async fn a_provider_with_a_player_of_its_own_is_never_asked_ahead_of_time() {
    let mut two = Two::new();
    let tracks = vec![two.here(0), two.elsewhere(1)];
    two.play(tracks).await;
    assert_eq!(two.status(), PlayerStatus::Playing);
    assert_eq!(two.asked(), [""; 0], "its track is only the next one");
    assert_eq!(two.fx.engine.queued_url(), None);

    two.fx.engine.finish();
    two.fx.pump().await;
    two.fx.settle().await;
    assert_eq!(two.asked(), ["t2"]);
    assert_eq!(two.told(), ["t2 volume 0.5", "t2 play"]);
    // Nor is a session kept for another time, as a stream is.
    two.send(Command::SetRepeat(RepeatMode::One)).await;
    two.say(SessionEvent::Finished).await;
    two.fx.settle().await;
    assert_eq!(two.asked(), ["t2", "t2"]);
}

#[tokio::test]
async fn the_player_stops_one_track_before_it_starts_the_next() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.elsewhere(1)];
    two.play(tracks).await;
    two.send(Command::Next).await;
    assert_eq!(
        two.told(),
        [
            "t1 volume 0.5",
            "t1 play",
            "t1 stop",
            "t2 volume 0.5",
            "t2 play"
        ]
    );
    assert_eq!(two.fx.playing().as_deref(), Some("t2"));
}

#[tokio::test]
async fn stopping_lets_go_of_the_providers_player() {
    for command in [
        Command::Stop,
        Command::ClearQueue,
        Command::RemoveFromQueue(0),
    ] {
        let mut two = Two::new();
        two.play(vec![two.elsewhere(0)]).await;
        two.told();
        two.send(command.clone()).await;
        assert_eq!(two.told(), ["t1 stop"], "{command:?}");
        assert_eq!(two.status(), PlayerStatus::Stopped, "{command:?}");
        // What it says afterwards is about a track nobody plays.
        two.say(SessionEvent::Playing).await;
        two.say(SessionEvent::Finished).await;
        assert_eq!(two.status(), PlayerStatus::Stopped, "{command:?}");
        assert_eq!(two.told(), [""; 0], "{command:?}");
    }
}

#[tokio::test]
async fn a_player_that_fails_stops_playback_and_says_why() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.here(1)];
    two.play(tracks).await;
    two.told();
    let mut events = two.fx.app.subscribe();
    two.say(SessionEvent::Failed(ProviderError::Other(
        "the player was closed".into(),
    )))
    .await;
    assert_eq!(errors(&mut events), ["the player was closed"]);
    assert_eq!(two.status(), PlayerStatus::Stopped);
    assert_eq!(two.told(), ["t1 stop"]);
    assert_eq!(two.fx.engine.loaded_url(), None, "it does not move on");
    // Pressing play tries the same track again.
    two.send(Command::TogglePlayPause).await;
    assert_eq!(two.told(), ["t1 volume 0.5", "t1 play"]);
    assert_eq!(two.status(), PlayerStatus::Playing);
}

#[tokio::test]
async fn a_player_that_cannot_be_started_is_reported_once() {
    let mut two = Two::new();
    two.player.set_broken(Some("the player is not there"));
    let mut events = two.fx.app.subscribe();
    let tracks = vec![two.elsewhere(0)];
    let result = two
        .fx
        .app
        .dispatch(Command::PlayTracks { tracks, start: 0 })
        .await;
    two.fx.settle().await;
    assert!(matches!(result, Err(CoreError::Provider(_))), "{result:?}");
    assert_eq!(errors(&mut events), ["the player is not there"]);
    assert_eq!(two.status(), PlayerStatus::Stopped);
    assert_eq!(two.told(), ["t1 volume 0.5", "t1 stop"]);
}

#[tokio::test]
async fn what_the_engine_says_is_not_taken_for_the_providers_player() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.here(1)];
    two.play(tracks).await;
    two.say(SessionEvent::Position(Duration::from_secs(9)))
        .await;
    for late in [
        AudioEvent::Position(Duration::from_secs(80)),
        AudioEvent::Finished,
        AudioEvent::State(EngineState::Idle),
        AudioEvent::Failed(AudioError::Stream("gone".into())),
        AudioEvent::Advanced("fake://t2".into()),
    ] {
        two.fx.app.on_audio_event(late).await;
    }
    let snapshot = two.fx.app.snapshot();
    assert_eq!(snapshot.status, PlayerStatus::Playing);
    assert_eq!(snapshot.position, Duration::from_secs(9));
    assert_eq!(two.fx.playing().as_deref(), Some("t1"));
}

#[tokio::test]
async fn a_track_loaded_while_paused_waits_for_play() {
    let mut two = Two::new();
    let tracks = vec![two.elsewhere(0), two.elsewhere(1)];
    two.play(tracks).await;
    two.send(Command::Pause).await;
    two.told();
    two.send(Command::RemoveFromQueue(0)).await;
    assert_eq!(two.told(), ["t1 stop", "t2 volume 0.5"]);
    assert_eq!(two.status(), PlayerStatus::Paused);
    assert_eq!(two.fx.playing().as_deref(), Some("t2"));
    two.send(Command::TogglePlayPause).await;
    assert_eq!(two.told(), ["t2 play"]);
    assert_eq!(two.status(), PlayerStatus::Playing);
}

#[tokio::test]
async fn a_player_that_was_slow_to_come_is_let_go_when_nobody_waits_for_it() {
    let mut two = Two::with(Some("t1"), true);
    let app = two.fx.app.clone();
    let tracks = vec![two.elsewhere(0)];
    let play =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    two.fx.settle().await;
    assert_eq!(two.asked(), ["t1"]);
    assert_eq!(two.status(), PlayerStatus::Loading);
    two.send(Command::Stop).await;
    two.gate.notify_one();
    play.await.expect("task ran").expect("nothing went wrong");
    two.fx.settle().await;
    assert_eq!(two.told(), ["t1 stop"], "never played");
    assert_eq!(two.status(), PlayerStatus::Stopped);
}

#[tokio::test]
async fn a_pause_while_the_providers_player_is_found_holds_when_it_comes() {
    let mut two = Two::with(Some("t1"), true);
    let app = two.fx.app.clone();
    let tracks = vec![two.elsewhere(0)];
    let play =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    two.fx.settle().await;
    assert_eq!(two.asked(), ["t1"]);
    assert_eq!(two.status(), PlayerStatus::Loading);

    two.send(Command::Pause).await;
    assert_eq!(two.status(), PlayerStatus::Paused);
    two.gate.notify_one();
    play.await.expect("task ran").expect("nothing went wrong");
    two.fx.settle().await;
    assert_eq!(two.told(), ["t1 volume 0.5"], "never told to play");
    assert_eq!(two.status(), PlayerStatus::Paused);
    assert_eq!(two.fx.playing().as_deref(), Some("t1"));

    two.send(Command::TogglePlayPause).await;
    assert_eq!(two.told(), ["t1 play"]);
    assert_eq!(two.status(), PlayerStatus::Playing);
}

#[tokio::test]
async fn a_player_nobody_was_told_of_is_refused() {
    let mut two = Two::with(None, false);
    let mut events = two.fx.app.subscribe();
    let tracks = vec![two.elsewhere(0)];
    let result = two
        .fx
        .app
        .dispatch(Command::PlayTracks { tracks, start: 0 })
        .await;
    two.fx.pump().await;
    assert!(
        matches!(result, Err(CoreError::UnexpectedPlayer(_))),
        "{result:?}"
    );
    assert_eq!(errors(&mut events).len(), 1);
    assert_eq!(two.status(), PlayerStatus::Stopped);
}

#[tokio::test]
async fn shutting_down_silences_the_providers_player() {
    let mut two = Two::new();
    two.play(vec![two.elsewhere(0)]).await;
    two.told();
    two.fx.app.shut_down().await;
    assert_eq!(two.told(), ["t1 stop"]);
    // With nothing playing elsewhere there is nobody to tell.
    two.fx.app.shut_down().await;
    assert_eq!(two.told(), [""; 0]);
}

#[tokio::test]
async fn a_track_that_ends_as_azmusic_closes_does_not_start_the_providers_player() {
    let mut two = Two::new();
    two.play(vec![two.here(0), two.elsewhere(1)]).await;
    assert_eq!(two.fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    two.fx.app.shut_down().await;

    two.fx.engine.finish();
    two.fx.pump().await;
    two.fx.settle().await;
    assert_eq!(two.asked(), [""; 0], "its service is asked nothing");
    assert_eq!(two.told(), [""; 0]);
    assert_eq!(two.fx.app.snapshot().queue_index, Some(0));
}

/// The program a provider plays in was started after azmusic looked for
/// it, and nobody asked for another look.
#[tokio::test]
async fn a_track_that_plays_has_what_was_missing_looked_for_again() {
    let needs = Arc::new(Needs(Mutex::new(missing_program())));
    let provider = FakeProvider::new()
        .with_requirements_of(needs.clone())
        .with_player(FakePlayer::new());
    let track = provider.tracks()[0].clone();
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );
    app.set_delays(Duration::ZERO, Duration::ZERO);
    app.check_requirements().await;

    needs.0.lock().unwrap().state = RequirementState::Ok;
    let mut events = app.subscribe();
    app.dispatch(Command::PlayTracks {
        tracks: vec![track],
        start: 0,
    })
    .await
    .unwrap();
    let told = async { while events.recv().await != Ok(Event::RequirementsChanged) {} };
    tokio::time::timeout(Duration::from_secs(5), told)
        .await
        .expect("it looked again");
    assert!(app.requirements().unwrap()[0].is_met());
}
