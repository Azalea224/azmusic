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
