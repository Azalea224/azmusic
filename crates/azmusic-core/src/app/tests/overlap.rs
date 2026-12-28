// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of things that happen at the same moment: a command while a
//! track is still being found, a track that ends as another is chosen,
//! and an engine that takes its time.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Instant;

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

#[tokio::test]
async fn a_listener_that_missed_the_first_word_of_a_stream_still_hears_it_end() {
    let fx = Fixture::new();
    fx.app.spawn_engine_listener();
    let tracks = fx.tracks[..2].to_vec();
    fx.app
        .dispatch(Command::PlayTracks { tracks, start: 0 })
        .await
        .expect("command succeeds");
    // The engine says more than is kept for a listener before the task
    // that listens gets a turn: what it said first of the stream, that
    // it plays, is gone when it does.
    for second in 0..100 {
        fx.engine
            .seek(Duration::from_secs(second))
            .expect("a stream is loaded");
    }
    quiet().await;

    fx.engine.finish();
    quiet().await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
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

/// As when the listener goes to its very end while it is paused: mpv then
/// ends it without playing anything.
#[tokio::test]
async fn a_track_that_ends_paused_leaves_the_next_paused() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::Pause).await;
    fx.engine.finish();
    fx.pump().await;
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

/// What the engine says at the moment the core first tells its listeners
/// anything, as the waker of one of them: it is woken by the thread that
/// tells, before that thread does anything more.
struct Ending {
    app: App,
    /// What the engine says, until it has said it.
    said: Mutex<Option<AudioEvent>>,
    /// Told when the core has done all that follows from it.
    done: Mutex<Option<mpsc::Receiver<()>>>,
}

impl Wake for Ending {
    fn wake(self: Arc<Self>) {
        let Some(said) = self.said.lock().expect("not poisoned").take() else {
            return;
        };
        let before = self.app.lock().load_generation;
        let (done, is_done) = mpsc::channel();
        let app = self.app.clone();
        // Heard on a thread of its own, as the engine is in the
        // application: this one is in the middle of telling its
        // listeners, and whoever else has something to tell waits for it.
        std::thread::spawn(move || {
            run(app.on_audio_event(said));
            let _ = done.send(());
        });
        // Until the core has taken it in: it is through with it, or has
        // made of it what it will and waits to say so.
        let patience = Instant::now() + PATIENCE;
        while is_done.try_recv().is_err() && self.app.lock().load_generation == before {
            assert!(Instant::now() < patience, "the core takes in what it hears");
            std::thread::yield_now();
        }
        *self.done.lock().expect("not poisoned") = Some(is_done);
    }
}

/// Carries out a command while the engine says `said` in the middle of
/// it: at the moment the core first tells its listeners of what the
/// command did, which is as early as anyone can know of it.
async fn told_in_the_middle(fx: &mut Fixture, command: Command, said: AudioEvent) {
    let ending = Arc::new(Ending {
        app: fx.app.clone(),
        said: Mutex::new(Some(said)),
        done: Mutex::default(),
    });
    let mut events = fx.app.subscribe();
    let mut waiting = std::pin::pin!(events.recv());
    let waker = Waker::from(ending.clone());
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    fx.app.dispatch(command).await.expect("command succeeds");
    let done = ending.done.lock().expect("not poisoned").take();
    let done = done.expect("the command told its listeners something");
    // Already told, or told before long.
    let _ = done.recv_timeout(PATIENCE);
    assert!(ending.said.lock().expect("not poisoned").is_none());
    fx.pump().await;
    fx.settle().await;
}

/// The first four tracks, playing from the one at `start`.
async fn four_playing_from(start: usize) -> Fixture {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start }).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    fx
}

/// Where the queue is and what plays there.
fn at(fx: &Fixture) -> (Option<usize>, PlayerStatus, Option<String>) {
    let snapshot = fx.app.snapshot();
    (
        snapshot.queue_index,
        snapshot.status,
        fx.engine.loaded_url(),
    )
}

fn playing_at(index: usize, url: &str) -> (Option<usize>, PlayerStatus, Option<String>) {
    (Some(index), PlayerStatus::Playing, Some(url.to_owned()))
}

#[tokio::test]
async fn a_track_that_ends_in_the_middle_of_next_is_skipped_once() {
    let mut fx = four_playing_from(0).await;
    told_in_the_middle(&mut fx, Command::Next, AudioEvent::Finished).await;
    assert_eq!(at(&fx), playing_at(1, "fake://t2"));
}

#[tokio::test]
async fn a_track_that_ends_in_the_middle_of_previous_is_gone_back_from_once() {
    let mut fx = four_playing_from(2).await;
    told_in_the_middle(&mut fx, Command::Previous, AudioEvent::Finished).await;
    assert_eq!(at(&fx), playing_at(1, "fake://t2"));
}

#[tokio::test]
async fn a_track_that_ends_in_the_middle_of_a_jump_leaves_the_track_chosen() {
    let mut fx = four_playing_from(0).await;
    told_in_the_middle(&mut fx, Command::JumpTo(2), AudioEvent::Finished).await;
    assert_eq!(at(&fx), playing_at(2, "fake://t3"));
}

#[tokio::test]
async fn a_track_that_ends_as_a_list_is_played_leaves_it_at_its_first_track() {
    let mut fx = four_playing_from(0).await;
    let tracks = fx.tracks[2..5].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    told_in_the_middle(&mut fx, play, AudioEvent::Finished).await;
    assert_eq!(fx.queue_ids(), ["t3", "t4", "t5"]);
    assert_eq!(at(&fx), playing_at(0, "fake://t3"));
}

#[tokio::test]
async fn a_track_that_ends_as_it_is_removed_is_followed_by_the_next_one() {
    let mut fx = four_playing_from(0).await;
    told_in_the_middle(&mut fx, Command::RemoveFromQueue(0), AudioEvent::Finished).await;
    assert_eq!(fx.queue_ids(), ["t2", "t3", "t4"]);
    assert_eq!(at(&fx), playing_at(0, "fake://t2"));
}

#[tokio::test]
async fn an_engine_that_goes_on_in_the_middle_of_a_jump_leaves_the_track_chosen() {
    let mut fx = playing_ahead(5).await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    // The engine went on to the second track just as the fourth was
    // chosen, and the core hears of it with the queue already moved.
    let went_on = AudioEvent::Advanced("fake://t2".into());
    told_in_the_middle(&mut fx, Command::JumpTo(3), went_on).await;
    assert_eq!(at(&fx), playing_at(3, "fake://t4"));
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

/// Three tracks, the first playing, with the wait before the track that
/// follows is looked for still to run.
async fn playing_with_the_look_ahead_to_come() -> Fixture {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(Duration::ZERO, AHEAD_DELAY);
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t1"));
    assert_eq!(fx.asked(), ["t1"]);
    fx
}

#[tokio::test(start_paused = true)]
async fn nothing_is_looked_for_ahead_once_azmusic_is_closing() {
    let mut fx = playing_with_the_look_ahead_to_come().await;
    fx.app.shut_down().await;
    // The wait that was running when it closed runs out.
    tokio::time::sleep(AHEAD_DELAY * 2).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1"]);
    assert_eq!(fx.engine.queued_url(), None);
}

#[tokio::test(start_paused = true)]
async fn a_track_that_ends_as_azmusic_closes_is_followed_by_nothing() {
    let mut fx = playing_with_the_look_ahead_to_come().await;
    fx.app.shut_down().await;
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    tokio::time::sleep(AHEAD_DELAY * 2).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1"], "the next track's source is not asked");
    assert_eq!(fx.engine.loaded_url(), None);
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
}

#[tokio::test]
async fn a_command_after_azmusic_closed_plays_nothing() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"]);
    fx.send(Command::Pause).await;
    assert_eq!(fx.engine.state(), EngineState::Paused);

    fx.app.shut_down().await;
    let last = fx.tracks[4].clone();
    for command in [
        Command::Play,
        Command::TogglePlayPause,
        Command::Next,
        Command::Previous,
        Command::JumpTo(2),
        Command::RemoveFromQueue(0),
        Command::PlayTracks {
            tracks: fx.tracks[2..4].to_vec(),
            start: 1,
        },
        // The last track, which more would be fetched to follow.
        Command::Next,
        Command::Stop,
        Command::TogglePlayPause,
        Command::StartRadio(last),
    ] {
        let what = format!("{command:?}");
        fx.send(command).await;
        fx.settle().await;
        // The stop further down would hide it from what follows the loop.
        assert_ne!(fx.engine.state(), EngineState::Playing, "after {what}");
    }
    assert_eq!(fx.asked(), ["t1", "t2"], "no source is asked for a stream");
    assert_eq!(fx.queue_ids(), ["t5"], "nor for what to play after it");
    assert_eq!(fx.engine.loaded_url(), None);
    assert_eq!(fx.engine.state(), EngineState::Idle);
}

#[tokio::test]
async fn a_link_opened_after_azmusic_closed_asks_nothing() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.app.shut_down().await;
    fx.send(Command::OpenLink("https://fake.example/track/t4".into()))
        .await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t1", "t2"]);
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
}

#[tokio::test]
async fn the_service_is_told_of_no_play_once_azmusic_is_closing() {
    let (mut fx, service) = Fixture::signed_in().await;
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);

    fx.app.shut_down().await;
    // The engine plays on for the moment azmusic takes to close.
    for state in [EngineState::Buffering, EngineState::Playing] {
        fx.app.on_audio_event(AudioEvent::State(state)).await;
    }
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);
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

/// An engine under which someone is quick with the keys: one command
/// comes while it loads a stream, and another just as it is told to
/// pause.
struct Pressed {
    inner: NullEngine,
    /// The core the commands go to. `None` until there is one.
    app: Mutex<Option<App>>,
    while_it_loads: Mutex<Option<Command>>,
    as_it_is_paused: Mutex<Option<Command>>,
}

impl Pressed {
    /// Carries out the command kept in `key`, the first time it is asked
    /// to. The engine is in the middle of being told something, so the
    /// command is one that waits for nothing.
    fn press(&self, key: &Mutex<Option<Command>>) {
        let Some(command) = key.lock().expect("not poisoned").take() else {
            return;
        };
        let app = self.app.lock().expect("not poisoned").clone();
        let app = app.expect("the core is there");
        let mut work = std::pin::pin!(app.dispatch(command));
        let done = work.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert!(matches!(done, Poll::Ready(Ok(()))), "{done:?}");
    }
}

impl AudioEngine for Pressed {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        self.press(&self.while_it_loads);
        self.inner.load(stream, autoplay)
    }

    fn play(&self) -> Result<(), AudioError> {
        self.inner.play()
    }

    fn pause(&self) -> Result<(), AudioError> {
        self.press(&self.as_it_is_paused);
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

#[tokio::test]
async fn a_play_as_the_engine_is_told_of_a_pause_made_while_it_loaded_holds() {
    let provider = FakeProvider::new();
    let tracks = provider.tracks()[..2].to_vec();
    let engine = Arc::new(Pressed {
        inner: NullEngine::new(),
        app: Mutex::default(),
        // Kept, since nothing is loaded yet for it to reach.
        while_it_loads: Mutex::new(Some(Command::Pause)),
        // Goes straight to the engine: by now the stream is loaded.
        as_it_is_paused: Mutex::new(Some(Command::Play)),
    });
    let mut audio = engine.subscribe();
    let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
    app.set_delays(Duration::ZERO, Duration::ZERO);
    *engine.app.lock().expect("not poisoned") = Some(app.clone());

    app.dispatch(Command::PlayTracks { tracks, start: 0 })
        .await
        .expect("command succeeds");
    for key in [&engine.while_it_loads, &engine.as_it_is_paused] {
        assert_eq!(*key.lock().expect("not poisoned"), None, "it was pressed");
    }
    while let Ok(event) = audio.try_recv() {
        app.on_audio_event(event).await;
    }
    // Pause, then Play: it plays.
    assert_eq!(engine.inner.state(), EngineState::Playing);
    assert_eq!(app.snapshot().status, PlayerStatus::Playing);
    // The engine and the core hold one another.
    engine.app.lock().expect("not poisoned").take();
}

/// An engine that at the end of a song plays out the sound it still
/// holds, and answers a stop only when that is over, as mpv does.
struct PlayedOut {
    inner: NullEngine,
    /// Told when a stop has come to wait for the sound.
    waits: Mutex<mpsc::Sender<()>>,
    /// The sound is over at the first word.
    over: Mutex<mpsc::Receiver<()>>,
    /// Whether there is sound to play out, at the next stop.
    sounds: AtomicBool,
    /// The tracks the source was asked for so far.
    asked: Arc<Mutex<Vec<String>>>,
    /// How many of them that were when the sound was over.
    asked_by_then: AtomicUsize,
}

impl PlayedOut {
    /// The engine, what hears of a stop that waits for the sound, and
    /// what ends the sound.
    fn new(asked: Arc<Mutex<Vec<String>>>) -> (Arc<Self>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (waits, has_come) = mpsc::channel();
        let (end_the_sound, over) = mpsc::channel();
        let engine = Self {
            inner: NullEngine::new(),
            waits: Mutex::new(waits),
            over: Mutex::new(over),
            sounds: AtomicBool::new(false),
            asked,
            asked_by_then: AtomicUsize::new(0),
        };
        (Arc::new(engine), has_come, end_the_sound)
    }
}

impl AudioEngine for PlayedOut {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        self.inner.load(stream, autoplay)
    }

    fn play(&self) -> Result<(), AudioError> {
        self.inner.play()
    }

    fn pause(&self) -> Result<(), AudioError> {
        self.inner.pause()
    }

    fn stop(&self) -> Result<(), AudioError> {
        if self.sounds.load(Ordering::SeqCst) {
            let waits = self.waits.lock().expect("not poisoned");
            waits.send(()).expect("the test listens");
            let over = self.over.lock().expect("not poisoned");
            over.recv_timeout(PATIENCE).expect("the sound ends");
            self.sounds.store(false, Ordering::SeqCst);
            let asked = self.asked.lock().expect("not poisoned").len();
            self.asked_by_then.store(asked, Ordering::SeqCst);
        }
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

/// The wait before a stream is asked for and the last sound of the song
/// before pass at the same time. One after the other they are a silence
/// that long again.
#[tokio::test]
async fn the_last_sound_of_a_song_does_not_hold_up_finding_the_next() {
    const WAIT: Duration = Duration::from_secs(1);
    let inner = FakeProvider::new();
    let tracks = inner.tracks()[..2].to_vec();
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let provider = Awkward {
        inner,
        slow: None,
        gate: Arc::default(),
        radio_fails: false,
        asked: asked.clone(),
    };
    let (engine, has_come, end_the_sound) = PlayedOut::new(asked.clone());
    let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
    // The second song is not found ahead of time.
    app.set_delays(Duration::ZERO, 10 * PATIENCE);
    app.spawn_engine_listener();
    app.dispatch(Command::PlayTracks { tracks, start: 0 })
        .await
        .expect("command succeeds");
    quiet().await;
    app.set_delays(WAIT, 10 * PATIENCE);

    // On a thread of its own, since the core may keep this one waiting.
    let sound = std::thread::spawn(move || {
        has_come
            .recv_timeout(PATIENCE)
            .expect("the engine is stopped");
        std::thread::sleep(WAIT + WAIT / 10);
        end_the_sound.send(()).expect("the engine waits");
        Instant::now()
    });
    engine.sounds.store(true, Ordering::SeqCst);
    engine.inner.finish();
    let ended = Instant::now();
    while engine.inner.loaded_url().as_deref() != Some("fake://t2") {
        assert!(ended.elapsed() < PATIENCE, "the next song is loaded");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let loaded = Instant::now();
    let silent = loaded.duration_since(sound.join().expect("the sound ended"));
    assert!(silent < WAIT / 2, "{silent:?} of silence");
    // For a source with a player of its own, being asked is playing.
    assert_eq!(*asked.lock().expect("not poisoned"), ["t1", "t2"]);
    assert_eq!(
        engine.asked_by_then.load(Ordering::SeqCst),
        1,
        "nothing is asked for until the last sound is over"
    );
    quiet().await;
    assert_eq!(app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(engine.inner.state(), EngineState::Playing);
}

/// Of a list of several songs the engine goes on to the next by itself,
/// whether or not there is a wait before the track that follows is asked
/// for.
#[tokio::test]
async fn what_the_engine_goes_on_to_after_a_song_is_silenced_while_the_next_is_found() {
    for wait in [Duration::ZERO, 10 * PATIENCE] {
        let (fx, _gate) = Fixture::awkward(Some(1), false);
        fx.app.set_delays(Duration::ZERO, 10 * PATIENCE);
        fx.app.spawn_engine_listener();
        let tracks = fx.tracks[..2].to_vec();
        fx.app
            .dispatch(Command::PlayTracks { tracks, start: 0 })
            .await
            .expect("command succeeds");
        quiet().await;
        fx.app.set_delays(wait, 10 * PATIENCE);

        fx.engine.finish();
        fx.engine
            .load(&StreamDescriptor::from_url("fake://of-the-list"), true)
            .expect("it plays");
        let ended = Instant::now();
        while fx.engine.loaded_url().is_some() {
            assert!(ended.elapsed() < PATIENCE, "it is silenced, {wait:?}");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        quiet().await;
        assert_eq!(shown(&fx), on(PlayerStatus::Loading, "t2"));
    }
}

/// The threads for what blocks are few, and a name that is looked up on a
/// network that does not answer keeps one for as long as that takes. With
/// all of them kept, the end of a song is still seen to.
#[test]
fn a_song_that_ends_is_silenced_and_followed_while_every_blocking_thread_is_busy() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .expect("a runtime");
    let (let_go, held) = mpsc::channel::<()>();
    runtime.block_on(async {
        let (fx, _gate) = Fixture::awkward(None, false);
        fx.app.set_delays(Duration::ZERO, 10 * PATIENCE);
        fx.app.spawn_engine_listener();
        let tracks = fx.tracks[..2].to_vec();
        fx.app
            .dispatch(Command::PlayTracks { tracks, start: 0 })
            .await
            .expect("command succeeds");
        quiet().await;
        fx.app.set_delays(Duration::from_millis(20), 10 * PATIENCE);
        tokio::task::spawn_blocking(move || held.recv());

        // It is the first of a list, and the engine goes on to the second.
        fx.engine.finish();
        fx.engine
            .load(&StreamDescriptor::from_url("fake://of-the-list"), true)
            .expect("it plays");
        let ended = Instant::now();
        while fx.engine.loaded_url().as_deref() != Some("fake://t2") {
            assert!(ended.elapsed() < PATIENCE, "the next song is loaded");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    drop(let_go);
}

/// A stop that was a long time coming is for the song it was asked after,
/// not for one that was loaded since.
#[tokio::test]
async fn a_stop_come_late_leaves_the_song_loaded_since() {
    let (fx, _gate) = Fixture::awkward(None, false);
    let tracks = fx.tracks[..2].to_vec();
    fx.app
        .dispatch(Command::PlayTracks { tracks, start: 0 })
        .await
        .expect("command succeeds");
    let before = fx.app.lock().load_generation;
    fx.app
        .dispatch(Command::JumpTo(1))
        .await
        .expect("command succeeds");
    fx.app.silence(before).expect("nothing is told");
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
}

/// How playback of the last track comes to an end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LastOf {
    TheQueue,
    /// More tracks are asked for, and waited for.
    WhatIsThereSoFar,
    ABroadcast,
    AStreamThatBroke,
}

/// The core with one track, which plays and is about to end on an engine
/// that then has sound to play out.
fn about_to_end(
    how: LastOf,
) -> (
    App,
    Arc<PlayedOut>,
    mpsc::Receiver<()>,
    mpsc::Sender<()>,
    AudioEvent,
) {
    let provider = FakeProvider::new();
    let tracks = provider.tracks()[..1].to_vec();
    let (engine, has_come, end_the_sound) = PlayedOut::new(Arc::default());
    let mut audio = engine.subscribe();
    let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
    app.set_delays(Duration::ZERO, Duration::ZERO);
    let mut settings = Settings::default();
    settings.playback.autoplay = how == LastOf::WhatIsThereSoFar;
    app.restore(settings);
    run(app.dispatch(Command::PlayTracks { tracks, start: 0 })).expect("command succeeds");
    while let Ok(event) = audio.try_recv() {
        run(app.on_audio_event(event));
    }
    assert_eq!(app.snapshot().status, PlayerStatus::Playing);
    app.lock().live = how == LastOf::ABroadcast;
    engine.sounds.store(true, Ordering::SeqCst);
    let last = if how == LastOf::AStreamThatBroke {
        AudioEvent::Failed(AudioError::Stream("the line broke".into()))
    } else {
        engine.inner.finish();
        AudioEvent::Finished
    };
    (app, engine, has_come, end_the_sound, last)
}

/// The window asks for the player's state as it draws, and stands still
/// for as long as the answer takes.
#[test]
fn the_player_answers_while_the_last_sound_of_all_runs_out() {
    for (how, shown) in [
        (LastOf::TheQueue, PlayerStatus::Stopped),
        (LastOf::WhatIsThereSoFar, PlayerStatus::Loading),
        (LastOf::ABroadcast, PlayerStatus::Stopped),
        (LastOf::AStreamThatBroke, PlayerStatus::Stopped),
    ] {
        let (app, engine, has_come, end_the_sound, last) = about_to_end(how);
        let hearing = std::thread::spawn({
            let app = app.clone();
            move || run(app.on_audio_event(last))
        });
        has_come
            .recv_timeout(PATIENCE)
            .expect("the engine is stopped");

        let (answer, answered) = mpsc::channel();
        std::thread::spawn({
            let app = app.clone();
            move || answer.send(app.snapshot().status)
        });
        let status = answered.recv_timeout(PATIENCE / 5);
        end_the_sound.send(()).expect("the engine waits");
        hearing.join().expect("the end is taken in");
        assert_eq!(status, Ok(shown), "{how:?}");
        assert_eq!(engine.inner.state(), EngineState::Idle, "{how:?}");
    }
}

/// What is chosen while the last sound runs out is not what the engine is
/// stopped for.
#[test]
fn a_play_while_the_last_sound_of_all_runs_out_plays() {
    for how in [
        LastOf::TheQueue,
        LastOf::ABroadcast,
        LastOf::AStreamThatBroke,
    ] {
        let (app, engine, has_come, end_the_sound, last) = about_to_end(how);
        let events = app.subscribe();
        let hearing = std::thread::spawn({
            let app = app.clone();
            move || run(app.on_audio_event(last))
        });
        has_come
            .recv_timeout(PATIENCE)
            .expect("the engine is stopped");
        let pressing = std::thread::spawn({
            let app = app.clone();
            move || run(app.dispatch(Command::TogglePlayPause))
        });
        wait_until_told(events, |snapshot| snapshot.status == PlayerStatus::Loading);
        end_the_sound.send(()).expect("the engine waits");
        hearing.join().expect("the end is taken in");
        let pressed = pressing.join().expect("the press is taken in");
        assert!(pressed.is_ok(), "{how:?}: {pressed:?}");
        assert_eq!(
            engine.inner.loaded_url().as_deref(),
            Some("fake://t1"),
            "{how:?}"
        );
        assert_eq!(engine.inner.state(), EngineState::Playing, "{how:?}");
    }
}

/// Of a list of several songs that is the last in the queue nothing plays
/// on either, whether or not more tracks are waited for.
#[tokio::test]
async fn what_the_engine_goes_on_to_after_the_last_track_is_silenced() {
    for autoplay in [false, true] {
        let mut fx = Fixture::new();
        let mut settings = Settings::default();
        settings.playback.autoplay = autoplay;
        fx.app.restore(settings);
        let tracks = fx.tracks[..1].to_vec();
        // Straight to the end, with nothing more found meanwhile.
        fx.app
            .dispatch(Command::PlayTracks { tracks, start: 0 })
            .await
            .expect("command succeeds");
        let mut said = Vec::new();
        while let Ok(event) = fx.audio.try_recv() {
            said.push(event);
        }
        for event in said {
            fx.app.on_audio_event(event).await;
        }
        assert_eq!(fx.app.queue().len(), 1);

        fx.engine
            .load(&StreamDescriptor::from_url("fake://of-the-list"), true)
            .expect("it plays");
        fx.app.on_audio_event(AudioEvent::Finished).await;
        assert_eq!(fx.engine.loaded_url(), None, "autoplay {autoplay}");
        let shown = if autoplay {
            PlayerStatus::Loading
        } else {
            PlayerStatus::Stopped
        };
        assert_eq!(fx.app.snapshot().status, shown, "autoplay {autoplay}");
    }
}

/// The state is let go of between the end of the last track and the wait
/// for more. What is chosen in that moment plays, and is not taken for the
/// track that ended.
#[tokio::test]
async fn what_is_chosen_as_the_last_track_ends_is_not_waited_past() {
    let mut fx = Fixture::new();
    let mut settings = Settings::default();
    settings.playback.autoplay = true;
    fx.app.restore(settings);
    let play = |track: usize| Command::PlayTracks {
        tracks: fx.tracks[track..=track].to_vec(),
        start: 0,
    };
    let (first, chosen) = (play(0), play(1));
    fx.app.dispatch(first).await.expect("command succeeds");
    let ended = fx.app.lock().load_generation;
    fx.app.dispatch(chosen).await.expect("command succeeds");

    let waits = fx.app.request_extension(false, Then::AdvanceAndWait(ended));
    assert_eq!(waits, None);
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(shown(&fx), on(PlayerStatus::Playing, "t2"));
}

/// mpv may say nothing of a Play or a Pause while it opens its output or
/// waits for the network. Each press has to do what the button shows all
/// the same, also before the engine has said a first word.
#[tokio::test]
async fn each_press_while_the_engine_buffers_undoes_the_one_before() {
    for heard in [false, true] {
        let fx = Fixture::new();
        let tracks = fx.tracks[..1].to_vec();
        let play = Command::PlayTracks { tracks, start: 0 };
        fx.app.dispatch(play).await.expect("command succeeds");
        if heard {
            let buffering = AudioEvent::State(EngineState::Buffering);
            fx.app.on_audio_event(buffering).await;
        }

        // The engine's own word of any press is not heard here.
        for (shown, engine) in [
            (PlayerStatus::Paused, EngineState::Paused),
            (PlayerStatus::Loading, EngineState::Playing),
            (PlayerStatus::Paused, EngineState::Paused),
        ] {
            let press = Command::TogglePlayPause;
            fx.app.dispatch(press).await.expect("command succeeds");
            assert_eq!(fx.app.snapshot().status, shown, "heard {heard}");
            assert_eq!(fx.engine.state(), engine, "heard {heard}");
        }
    }
}

/// An address that is a playlist, as some stations' are: mpv is idle for a
/// moment before it opens what the playlist names.
#[tokio::test]
async fn a_pause_holds_while_the_engine_reads_a_playlist() {
    let fx = Fixture::new();
    let tracks = fx.tracks[..1].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    fx.app.dispatch(play).await.expect("command succeeds");
    let say = |state| fx.app.on_audio_event(AudioEvent::State(state));
    say(EngineState::Buffering).await;
    let pause = Command::Pause;
    fx.app.dispatch(pause).await.expect("command succeeds");
    for state in [EngineState::Idle, EngineState::Buffering] {
        say(state).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused, "{state:?}");
    }
}

/// What was stopped while it buffered has nothing left to pause.
#[tokio::test]
async fn a_pause_after_a_stop_while_buffering_shows_nothing() {
    let fx = Fixture::new();
    let tracks = fx.tracks[..1].to_vec();
    let play = Command::PlayTracks { tracks, start: 0 };
    fx.app.dispatch(play).await.expect("command succeeds");
    let buffering = AudioEvent::State(EngineState::Buffering);
    fx.app.on_audio_event(buffering).await;
    let stop = Command::Stop;
    fx.app.dispatch(stop).await.expect("command succeeds");
    let paused = fx.app.dispatch(Command::Pause).await;
    assert!(paused.is_err(), "nothing is loaded");
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
}
