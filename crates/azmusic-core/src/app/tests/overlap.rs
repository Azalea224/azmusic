// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of things that happen at the same moment: a command while a
//! track is still being found, a track that ends as another is chosen,
//! and an engine that takes its time.

use std::sync::mpsc;

use super::*;

/// Lets every task that can run do so, the engine listener included.
async fn quiet() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

/// What the player shows: its status and the track it is on.
fn shown(fx: &Fixture) -> (PlayerStatus, Option<String>) {
    (fx.app.snapshot().status, fx.playing())
}

fn on(status: PlayerStatus, track: &str) -> (PlayerStatus, Option<String>) {
    (status, Some(track.to_owned()))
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
async fn a_slow_search_does_not_hold_up_what_the_engine_says() {
    // The second track's stream takes its time. The engine is listened
    // to by the task that does so in the application.
    let (fx, gate) = Fixture::awkward(Some(1), false);
    fx.app.spawn_engine_listener();
    let tracks = fx.tracks[..4].to_vec();
    fx.app
        .dispatch(Command::PlayTracks { tracks, start: 0 })
        .await
        .expect("command succeeds");
    quiet().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));

    // The first track ends, and the one that follows is being found.
    fx.engine.finish();
    quiet().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t2"));

    // Another is chosen meanwhile. It plays, and is shown to.
    fx.app
        .dispatch(Command::JumpTo(2))
        .await
        .expect("command succeeds");
    quiet().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t3"));
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t3"));

    // And when it ends, the queue moves on.
    fx.engine.finish();
    quiet().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t4"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t4"));

    // The answer nobody waits for any more changes nothing.
    gate.notify_one();
    quiet().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t4"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t4"));
    assert_eq!(fx.asked(), ["t1", "t2", "t3", "t4"]);
}

/// Begins playing the first two tracks, the first of which is slow to
/// find, and waits until its stream is being asked for.
async fn finding_the_first() -> (
    Fixture,
    Arc<tokio::sync::Notify>,
    tokio::task::JoinHandle<Result<(), CoreError>>,
) {
    let (mut fx, gate) = Fixture::awkward(Some(0), false);
    let tracks = fx.tracks[..2].to_vec();
    let app = fx.app.clone();
    let play =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    fx.settle().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t1"));
    assert_eq!(fx.asked(), ["t1"]);
    (fx, gate, play)
}

#[tokio::test]
async fn a_pause_while_a_track_is_found_holds_when_it_is() {
    let (mut fx, gate, play) = finding_the_first().await;
    let mut events = fx.app.subscribe();
    fx.send(Command::Pause).await;
    // Said at once: a client that shows "playing" for a track being
    // loaded, as MPRIS does, would otherwise go on showing it.
    assert_eq!(shown(&fx), on(PlayerStatus::Paused, "t1"));
    let told = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Player(snapshot) => Some(snapshot.status),
            _ => None,
        })
        .last();
    assert_eq!(told, Some(PlayerStatus::Paused));

    gate.notify_one();
    play.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    assert_eq!(fx.engine.state(), EngineState::Paused);
    assert_eq!(shown(&fx), on(PlayerStatus::Paused, "t1"));
    assert_eq!(fx.asked(), ["t1", "t2"], "asked once, as for any load");

    fx.send(Command::Play).await;
    assert_eq!(fx.engine.state(), EngineState::Playing);
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));
}

#[tokio::test]
async fn the_last_word_while_a_track_is_found_is_the_one_that_holds() {
    let (mut fx, gate, play) = finding_the_first().await;
    // The key that pauses and resumes, pressed twice.
    fx.send(Command::TogglePlayPause).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Paused, "t1"));
    fx.send(Command::TogglePlayPause).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t1"));
    fx.send(Command::Pause).await;
    fx.send(Command::Play).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t1"));

    gate.notify_one();
    play.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.state(), EngineState::Playing);
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));
}

#[tokio::test]
async fn a_track_removed_while_it_is_found_paused_leaves_the_next_paused() {
    let (mut fx, gate, play) = finding_the_first().await;
    fx.send(Command::Pause).await;
    fx.send(Command::RemoveFromQueue(0)).await;
    gate.notify_one();
    play.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.engine.state(), EngineState::Paused);
    assert_eq!(shown(&fx), on(PlayerStatus::Paused, "t2"));
}

#[tokio::test]
async fn a_pause_while_more_tracks_are_fetched_holds_when_they_come() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    // The fetch has started but has had no chance to finish.
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    fx.send(Command::Pause).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.engine.state(), EngineState::Paused);
    assert_eq!(shown(&fx), on(PlayerStatus::Paused, "t2"));
}

#[tokio::test]
async fn a_paused_track_that_buffers_is_still_shown_as_paused() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    let buffers = || AudioEvent::State(EngineState::Buffering);

    // Waiting for more of the stream, it is about to play on.
    fx.app.on_audio_event(buffers()).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);
    fx.app
        .on_audio_event(AudioEvent::State(EngineState::Playing))
        .await;

    // Paused, it is not, whatever the engine fetches meanwhile.
    fx.send(Command::Pause).await;
    fx.app.on_audio_event(buffers()).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
    fx.send(Command::Play).await;
    fx.app.on_audio_event(buffers()).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);
}

#[tokio::test]
async fn stop_holds_when_more_tracks_arrive_after_it() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    // The last track ends before what follows it has been fetched.
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    fx.send(Command::Stop).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    fx.settle().await;
    fx.settle().await;
    assert_eq!(shown(&fx), (PlayerStatus::Stopped, None));
    assert_eq!(fx.engine.loaded_url(), None);
    // They are added all the same, behind the track the queue is on.
    assert_eq!(fx.queue_ids(), ["t1", "t2", "t3", "t4", "t5"]);
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
}

#[tokio::test]
async fn stop_after_next_at_the_end_holds_too() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    // Next on the last track: on to the first new one when it comes.
    fx.send(Command::Next).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));

    fx.send(Command::Stop).await;
    fx.settle().await;
    fx.settle().await;
    assert_eq!(shown(&fx), (PlayerStatus::Stopped, None));
    assert_eq!(fx.engine.loaded_url(), None);
    assert_eq!(fx.app.snapshot().queue_index, Some(0));

    // Nor is that Next remembered when the same track is played again.
    fx.send(Command::SetAutoplay(false)).await;
    fx.send(Command::TogglePlayPause).await;
    fx.settle().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));
}

#[tokio::test]
async fn a_track_that_ends_as_next_is_pressed_is_skipped_once() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    // The track ends, and Next is pressed before the core has heard.
    fx.engine.finish();
    fx.app
        .dispatch(Command::Next)
        .await
        .expect("command succeeds");
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().queue_index, Some(1));
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));

    // The track that is playing ends like any other.
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t3"));
}

#[tokio::test]
async fn a_track_that_ends_while_the_next_is_found_is_skipped_once() {
    let (mut fx, gate) = Fixture::awkward(Some(1), false);
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    fx.engine.finish();
    let app = fx.app.clone();
    let next = tokio::spawn(async move { app.dispatch(Command::Next).await });
    tokio::task::yield_now().await;
    // Heard while the second track's stream is still being found.
    fx.pump().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t2"));

    gate.notify_one();
    next.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().queue_index, Some(1));
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
}

#[tokio::test]
async fn a_track_that_ends_as_stop_is_pressed_stays_stopped() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    fx.engine.finish();
    fx.app
        .dispatch(Command::Stop)
        .await
        .expect("command succeeds");
    fx.pump().await;
    fx.settle().await;
    assert_eq!(shown(&fx), (PlayerStatus::Stopped, None));
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
    assert_eq!(fx.engine.loaded_url(), None);
}

#[tokio::test]
async fn a_failure_of_the_track_before_is_not_the_new_ones() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    let mut events = fx.app.subscribe();
    let broke = || AudioEvent::Failed(AudioError::Stream("the stream broke off".into()));

    // The first track's stream breaks as the second is chosen, and the
    // core hears of it only after it has handed the engine the second.
    fx.app
        .dispatch(Command::Next)
        .await
        .expect("command succeeds");
    fx.app.on_audio_event(broke()).await;
    fx.pump().await;
    fx.settle().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(errors(&mut events), [""; 0]);

    // The same after a stop: there is nothing left to say it of.
    fx.send(Command::Stop).await;
    fx.app.on_audio_event(broke()).await;
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(errors(&mut events), [""; 0]);

    // One of the track that is playing counts as before: its stream
    // was found a while ago and is looked for again, and a second
    // failure stops playback and is told.
    fx.send(Command::TogglePlayPause).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    fx.app.on_audio_event(broke()).await;
    fx.pump().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    assert_eq!(errors(&mut events), [""; 0]);
    fx.app.on_audio_event(broke()).await;
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(errors(&mut events).len(), 1);
}

#[tokio::test]
async fn previous_after_a_stop_goes_back_wherever_the_track_had_got_to() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks.clone();
    fx.send(Command::PlayTracks { tracks, start: 1 }).await;
    fx.send(Command::Seek(Duration::from_secs(30))).await;
    fx.send(Command::Stop).await;

    // Nothing is loaded to go back to the beginning of.
    fx.send(Command::Previous).await;
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
}

/// An engine whose `load` waits until it is let through, as mpv's does
/// while it closes a stream that came in pieces.
struct Held {
    inner: NullEngine,
    /// Told each time a load has begun.
    begun: Mutex<mpsc::Sender<()>>,
    /// One load goes through for each word.
    through: Mutex<mpsc::Receiver<()>>,
}

impl AudioEngine for Held {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        self.begun
            .lock()
            .expect("not poisoned")
            .send(())
            .expect("the test listens");
        self.through
            .lock()
            .expect("not poisoned")
            .recv()
            .expect("the test lets it through");
        self.inner.load(stream, autoplay)
    }

    fn play(&self) -> Result<(), AudioError> {
        self.inner.play()
    }

    fn pause(&self) -> Result<(), AudioError> {
        self.inner.pause()
    }

    fn stop(&self) -> Result<(), AudioError> {
        self.inner.stop()
    }

    fn seek(&self, position: Duration) -> Result<(), AudioError> {
        self.inner.seek(position)
    }

    fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        self.inner.set_volume(volume)
    }

    fn set_speed(&self, speed: f32) -> Result<(), AudioError> {
        self.inner.set_speed(speed)
    }

    fn queue_next(&self, stream: Option<&StreamDescriptor>) -> Result<(), AudioError> {
        self.inner.queue_next(stream)
    }

    fn subscribe(&self) -> broadcast::Receiver<AudioEvent> {
        self.inner.subscribe()
    }
}

/// The core around an engine that holds each load back, on threads of
/// its own: a command that waits for the engine keeps its thread.
struct Slowly {
    app: App,
    engine: Arc<Held>,
    tracks: Vec<Track>,
    audio: broadcast::Receiver<AudioEvent>,
    begun: mpsc::Receiver<()>,
    through: mpsc::Sender<()>,
}

/// How long a test waits for what must come before it gives up.
const PATIENCE: Duration = Duration::from_secs(10);

/// A command being carried out on a thread of its own.
struct Sent(mpsc::Receiver<Result<(), String>>);

impl Sent {
    /// Waits until the command is done, which it must be before long.
    fn join(self) {
        self.0
            .recv_timeout(PATIENCE)
            .expect("the command is done before long")
            .expect("the command succeeds");
    }
}

impl Slowly {
    fn new() -> Self {
        let provider = FakeProvider::new();
        let tracks = provider.tracks().to_vec();
        let (begun, has_begun) = mpsc::channel();
        let (through, let_through) = mpsc::channel();
        let engine = Arc::new(Held {
            inner: NullEngine::new(),
            begun: Mutex::new(begun),
            through: Mutex::new(let_through),
        });
        let audio = engine.subscribe();
        let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        Self {
            app,
            engine,
            tracks,
            audio,
            begun: has_begun,
            through,
        }
    }

    /// Carries out a command on a thread of its own.
    fn send(&self, command: Command) -> Sent {
        let app = self.app.clone();
        let (done, is_done) = mpsc::channel();
        std::thread::spawn(move || {
            let result = run(async move { app.dispatch(command).await });
            let _ = done.send(result.map_err(|error| error.to_string()));
        });
        Sent(is_done)
    }

    /// Waits until the engine has been asked to load a stream.
    fn wait_for_a_load(&self) {
        self.begun
            .recv_timeout(PATIENCE)
            .expect("the engine is asked to load");
    }

    fn let_through(&self) {
        self.through.send(()).expect("the engine waits");
    }

    /// The player's state, asked for on a thread of its own: it is not to
    /// wait for the engine.
    fn snapshot(&self) -> PlayerSnapshot {
        let app = self.app.clone();
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = answer.send(app.snapshot());
        });
        answered
            .recv_timeout(PATIENCE)
            .expect("the player's state can be asked for while the engine loads")
    }

    /// Has the core hear what the engine has said so far.
    fn hear(&mut self) {
        while let Ok(event) = self.audio.try_recv() {
            run(self.app.on_audio_event(event));
        }
    }
}

/// Runs something of the core's to its end on this thread.
fn run<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime")
        .block_on(work)
}

/// Waits until listeners are told this of the player.
fn wait_until_told(
    mut events: broadcast::Receiver<Event>,
    what: impl Fn(&PlayerSnapshot) -> bool + Send + 'static,
) {
    let (told, heard) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(event) = events.blocking_recv() {
            if matches!(&event, Event::Player(snapshot) if what(snapshot)) {
                let _ = told.send(());
                return;
            }
        }
    });
    heard.recv_timeout(PATIENCE).expect("listeners are told");
}

#[test]
fn the_player_answers_while_the_engine_takes_its_time_to_load() {
    let mut slowly = Slowly::new();
    let tracks = slowly.tracks[..2].to_vec();
    let play = slowly.send(Command::PlayTracks { tracks, start: 0 });
    slowly.wait_for_a_load();

    let snapshot = slowly.snapshot();
    assert_eq!(snapshot.status, PlayerStatus::Loading);
    assert_eq!(
        snapshot.track.map(|track| track.id.raw().to_owned()),
        Some("t1".to_owned())
    );
    assert_eq!(slowly.app.queue().len(), 2);

    slowly.let_through();
    play.join();
    slowly.hear();
    assert_eq!(
        slowly.engine.inner.loaded_url().as_deref(),
        Some("fake://t1")
    );
    assert_eq!(slowly.app.snapshot().status, PlayerStatus::Playing);
}

#[test]
fn a_stop_while_the_engine_loads_leaves_nothing_playing() {
    let mut slowly = Slowly::new();
    let events = slowly.app.subscribe();
    let tracks = slowly.tracks[..2].to_vec();
    let play = slowly.send(Command::PlayTracks { tracks, start: 0 });
    slowly.wait_for_a_load();

    let stop = slowly.send(Command::Stop);
    wait_until_told(events, |snapshot| snapshot.status == PlayerStatus::Stopped);
    slowly.let_through();
    play.join();
    stop.join();
    slowly.hear();
    assert_eq!(slowly.engine.inner.loaded_url(), None);
    assert_eq!(slowly.engine.inner.state(), EngineState::Idle);
    assert_eq!(slowly.app.snapshot().status, PlayerStatus::Stopped);
}

#[test]
fn another_track_chosen_while_the_engine_loads_is_the_one_that_plays() {
    let mut slowly = Slowly::new();
    let events = slowly.app.subscribe();
    let tracks = slowly.tracks[..2].to_vec();
    let play = slowly.send(Command::PlayTracks { tracks, start: 0 });
    slowly.wait_for_a_load();

    let jump = slowly.send(Command::JumpTo(1));
    wait_until_told(events, |snapshot| {
        snapshot.track.as_ref().map(|track| track.id.raw()) == Some("t2")
    });
    // The first track's load goes through, and then the second's.
    slowly.let_through();
    slowly.wait_for_a_load();
    slowly.let_through();
    play.join();
    jump.join();
    slowly.hear();
    assert_eq!(
        slowly.engine.inner.loaded_url().as_deref(),
        Some("fake://t2")
    );
    assert_eq!(slowly.engine.inner.state(), EngineState::Playing);
    let snapshot = slowly.app.snapshot();
    assert_eq!(snapshot.status, PlayerStatus::Playing);
    assert_eq!(snapshot.queue_index, Some(1));
}

#[test]
fn a_pause_while_the_engine_loads_holds_once_it_has() {
    let mut slowly = Slowly::new();
    let tracks = slowly.tracks[..2].to_vec();
    let play = slowly.send(Command::PlayTracks { tracks, start: 0 });
    slowly.wait_for_a_load();

    // Taken at once: there is nothing in the engine to pause yet.
    slowly.send(Command::Pause).join();
    assert_eq!(slowly.snapshot().status, PlayerStatus::Paused);
    slowly.let_through();
    play.join();
    slowly.hear();
    assert_eq!(
        slowly.engine.inner.loaded_url().as_deref(),
        Some("fake://t1")
    );
    assert_eq!(slowly.engine.inner.state(), EngineState::Paused);
    assert_eq!(slowly.app.snapshot().status, PlayerStatus::Paused);
}
