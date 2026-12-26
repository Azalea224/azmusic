// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The program of a source that is switched off: started when a song
//! queued before is to play, and not left running.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use azmusic_provider::testkit::FakeProvider;
use azmusic_provider::{Provider, ResolveOptions, SaveTarget};
use tokio::time::sleep;

use super::{Restarted, Stuck, known_track, made_up, restarted, restarted_with};

const MINUTE: Duration = Duration::from_secs(60);

impl Restarted {
    /// Whether the `nth` program that was started still runs.
    fn runs(&self, nth: usize) -> bool {
        !self.serving.lock().unwrap()[nth].is_finished()
    }

    fn started(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }
}

/// Lets whatever is ready run, with no time passing.
pub(super) async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn switched_off_with_nothing_waiting_the_program_is_ended_at_once() {
    let source = restarted();
    source.remote.track(&known_track()).await.unwrap();
    assert!(source.runs(0));

    source.remote.set_switched_on(false).await;
    // Before that came back: the add-on saw its input close and ended.
    assert!(!source.runs(0));
    let first = source.serving.lock().unwrap().remove(0);
    assert!(matches!(first.await, Ok(Ok(()))));
    assert_eq!(source.started(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_song_queued_from_a_source_that_is_off_still_plays_and_its_program_is_ended_after() {
    let source = restarted_with(|| Arc::new(made_up()));
    let remote = &source.remote;
    remote.set_switched_on(false).await;
    assert_eq!(source.started(), 0);

    // The core asks for the stream of a song that was queued before the
    // source was switched off. Nothing is refused.
    let options = ResolveOptions::default();
    remote
        .playback(&known_track(), &options)
        .await
        .expect("it plays");
    assert_eq!(source.started(), 1);

    // The next one, two minutes on, finds the program still there.
    sleep(2 * MINUTE).await;
    remote
        .playback(&known_track(), &options)
        .await
        .expect("it plays");
    assert_eq!(source.started(), 1);

    // Three minutes are counted from the last thing asked.
    sleep(3 * MINUTE - Duration::from_secs(1)).await;
    settle().await;
    assert!(source.runs(0));
    sleep(Duration::from_secs(2)).await;
    settle().await;
    assert!(!source.runs(0), "nothing ended it");

    // And a later song starts it again, at once, to be ended the same
    // way.
    remote
        .playback(&known_track(), &options)
        .await
        .expect("it plays");
    assert_eq!(source.started(), 2);
    assert!(source.runs(1));
    sleep(3 * MINUTE + Duration::from_secs(1)).await;
    settle().await;
    assert!(!source.runs(1));
    assert_eq!(source.started(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_program_is_not_ended_while_something_waits_for_it() {
    let stuck = Stuck::default();
    let source = {
        let stuck = stuck.clone();
        restarted_with(move || Arc::new(stuck.clone()))
    };
    let source = Arc::new(source);
    // A save, which this end sets no limit to, is under way.
    let saving = {
        let source = source.clone();
        tokio::spawn(async move {
            let track = FakeProvider::new().tracks()[0].clone();
            let target = SaveTarget::new("/nowhere", "abc").unwrap();
            let options = ResolveOptions::default();
            source.remote.save(&track, &target, &options).await
        })
    };
    settle().await;
    assert_eq!(source.started(), 1);

    // Switched off under it, the program is left to finish.
    source.remote.set_switched_on(false).await;
    assert!(source.runs(0));
    sleep(30 * MINUTE).await;
    settle().await;
    assert!(source.runs(0));
    assert!(!saving.is_finished());

    // Other things asked meanwhile come and go.
    source.remote.sign_out().await.expect("it answers");
    sleep(10 * MINUTE).await;
    settle().await;
    assert!(source.runs(0));

    // The save is given up. Three minutes after that, and no sooner,
    // the program is ended.
    saving.abort();
    settle().await;
    sleep(3 * MINUTE - Duration::from_secs(1)).await;
    settle().await;
    assert!(source.runs(0));
    sleep(Duration::from_secs(2)).await;
    settle().await;
    assert!(!source.runs(0));
    assert_eq!(source.started(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_program_of_a_source_that_is_on_is_left_running() {
    let source = restarted();
    let remote = &source.remote;
    remote.track(&known_track()).await.unwrap();
    sleep(60 * MINUTE).await;
    settle().await;
    assert!(source.runs(0));

    // Told that it is on, which it was taken for: nothing changes.
    remote.set_switched_on(true).await;
    sleep(60 * MINUTE).await;
    settle().await;
    assert!(source.runs(0));
    assert_eq!(source.started(), 1);
}

#[tokio::test(start_paused = true)]
async fn switched_on_again_the_program_is_kept() {
    let source = restarted();
    let remote = &source.remote;
    remote.set_switched_on(false).await;
    remote.track(&known_track()).await.unwrap();
    sleep(MINUTE).await;

    // On again before the three minutes are over.
    remote.set_switched_on(true).await;
    sleep(60 * MINUTE).await;
    settle().await;
    assert!(source.runs(0));
    remote.track(&known_track()).await.unwrap();
    assert_eq!(source.started(), 1);
}

#[tokio::test(start_paused = true)]
async fn told_again_that_it_is_off_a_running_program_keeps_its_three_minutes() {
    // The binary tells every add-on how it stands whenever any setting
    // changes: a volume change must not end the program a queued song
    // just started.
    let source = restarted();
    let remote = &source.remote;
    remote.set_switched_on(false).await;
    remote.track(&known_track()).await.unwrap();
    for _ in 0..5 {
        sleep(Duration::from_secs(30)).await;
        remote.set_switched_on(false).await;
        settle().await;
        assert!(source.runs(0));
    }
    // And they are not begun afresh by it either.
    sleep(Duration::from_secs(31)).await;
    settle().await;
    assert!(!source.runs(0));
}

#[tokio::test(start_paused = true)]
async fn shut_down_ends_the_program_of_a_source_that_is_off_and_what_waits_for_it() {
    let source = restarted();
    let remote = &source.remote;
    remote.set_switched_on(false).await;
    remote.track(&known_track()).await.unwrap();
    remote.shut_down().await;
    assert!(!source.runs(0));
    // Nothing is left keeping time for a program that is gone.
    sleep(10 * MINUTE).await;
    remote.track(&known_track()).await.unwrap();
    assert_eq!(source.started(), 2);
}
