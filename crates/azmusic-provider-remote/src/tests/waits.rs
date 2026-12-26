// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How long an add-on is waited for, and what becomes of one that does
//! not answer.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use azmusic_provider::{AuthState, Provider, ProviderError};
use tokio::time::Instant;

use super::{Restarted, Stuck, by_hand, restarted_with, until};

#[tokio::test(start_paused = true)]
async fn who_is_signed_in_is_waited_for_fifteen_seconds_and_then_the_add_on_is_ended() {
    let (remote, mut add_on) = by_hand();
    let began = Instant::now();
    let asking = tokio::spawn(async move {
        let state = remote.auth_state().await;
        (remote, state, began.elapsed())
    });
    add_on.called("auth_state").await;
    let (remote, state, waited) = asking.await.unwrap();
    assert_eq!(state, AuthState::SignedOut);
    assert_eq!(waited, Duration::from_secs(15));
    // Not told that the answer is no longer wanted: ended.
    assert_eq!(add_on.lines.next_line().await.unwrap(), None);
    assert_eq!(remote.process_id(), None);
}

#[tokio::test(start_paused = true)]
async fn what_a_source_needs_is_waited_for_fifteen_seconds_and_then_the_add_on_is_ended() {
    let (remote, mut add_on) = by_hand();
    let began = Instant::now();
    let asking = tokio::spawn(async move {
        let needed = remote.requirements().await;
        (needed, began.elapsed())
    });
    add_on.called("requirements").await;
    let (needed, waited) = asking.await.unwrap();
    assert_eq!(needed, []);
    assert_eq!(waited, Duration::from_secs(15));
    assert_eq!(add_on.lines.next_line().await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_does_not_answer_in_time_is_ended_and_started_afresh() {
    let stuck = Stuck::default();
    let Restarted {
        remote,
        starts,
        serving,
    } = {
        let stuck = stuck.clone();
        restarted_with(move || Arc::new(stuck.clone()))
    };
    let remote = Arc::new(remote);
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    // Something else waits for it too, with no limit of this end's.
    let saving = {
        let remote = remote.clone();
        tokio::spawn(async move {
            let track = azmusic_provider::testkit::FakeProvider::new().tracks()[0].clone();
            let target = azmusic_provider::SaveTarget::new("/nowhere", "abc").unwrap();
            let options = azmusic_provider::ResolveOptions::default();
            remote.save(&track, &target, &options).await
        })
    };
    let error = remote.home().await.unwrap_err();
    assert_eq!(
        error,
        ProviderError::Other("The Fake Music add-on did not answer in time.".into())
    );
    // The link was closed: the add-on's end saw it and ended, and what
    // else waited failed in words.
    let first = serving.lock().unwrap().remove(0);
    assert!(matches!(first.await, Ok(Ok(()))));
    until("the add-on to drop the call", || {
        stuck.given_up.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(
        saving.await.unwrap().unwrap_err(),
        ProviderError::Other("The Fake Music add-on stopped before it answered.".into())
    );

    // It was started long ago, so the next thing asked starts it again
    // at once.
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}
