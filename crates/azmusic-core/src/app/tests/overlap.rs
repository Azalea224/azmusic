// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of things that happen at the same moment: a command while a
//! track is still being found, a track that ends as another is chosen,
//! and an engine that takes its time.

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
