// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of things that happen at the same moment: a command while a
//! track is still being found, a track that ends as another is chosen,
//! and an engine that takes its time.

use super::*;

/// What the player shows: its status and the track it is on.
fn shown(fx: &Fixture) -> (PlayerStatus, Option<String>) {
    (fx.app.snapshot().status, fx.playing())
}

fn on(status: PlayerStatus, track: &str) -> (PlayerStatus, Option<String>) {
    (status, Some(track.to_owned()))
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
