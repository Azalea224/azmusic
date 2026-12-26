// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Who is signed in, when the add-on cannot be asked.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{ProviderId, TrackId};
use azmusic_provider::testkit::FakeProvider;
use azmusic_provider::{
    Account, AuthState, Capabilities, Capability, MemorySecrets, Playback, Provider, ProviderError,
    ResolveOptions, Result, SecretStore,
};
use serde_json::json;
use tokio::time::Instant;

use super::{Restarted, by_hand, known_track, manifest, restarted, restarted_with};
use crate::RemoteProvider;

/// A source somebody is always signed in to.
struct Member;

fn somebody() -> Account {
    Account {
        name: "Somebody".into(),
        avatar_url: None,
        premium: Some(true),
    }
}

#[async_trait]
impl Provider for Member {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("fake").unwrap())
    }

    fn display_name(&self) -> &str {
        "Member"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none().with(Capability::Auth)
    }

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn auth_state(&self) -> AuthState {
        AuthState::SignedIn(somebody())
    }
}

#[tokio::test(start_paused = true)]
async fn who_was_last_heard_to_be_signed_in_is_answered_while_the_add_on_rests() {
    let Restarted {
        remote,
        starts,
        serving,
    } = restarted();
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    let account = remote
        .sign_in(FakeProvider::credentials())
        .await
        .expect("it signs in");
    let signed_in = AuthState::SignedIn(account);

    // The add-on ends by itself. Nobody was signed out by that, and
    // nothing is waited for.
    serving.lock().unwrap()[0].abort();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let asked = Instant::now();
    assert!(remote.track(&known_track()).await.is_err());
    assert_eq!(remote.auth_state().await, signed_in);
    assert_eq!(asked.elapsed(), Duration::ZERO);
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    // Started again, it is the add-on that says: the made-up service
    // keeps no sign-in from one program to the next.
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(starts.load(Ordering::SeqCst), 2);

    // A sign-out that worked is remembered the same way.
    remote
        .sign_in(FakeProvider::credentials())
        .await
        .expect("it signs in");
    remote.sign_out().await.expect("it signs out");
    serving.lock().unwrap()[1].abort();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn never_heard_and_resting_the_add_on_is_waited_for_and_asked_once() {
    let Restarted {
        remote,
        starts,
        serving,
    } = restarted_with(|| Arc::new(Member));
    // Something else started the program, as what a source needs is
    // asked beside who is signed in when azmusic starts, and it ended.
    assert_eq!(remote.requirements().await, []);
    serving.lock().unwrap()[0].abort();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(remote.track(&known_track()).await.is_err());

    // Not "nobody" for the whole session: the six seconds of the rest
    // that are left are waited out, and the add-on says.
    let asked = Instant::now();
    assert_eq!(remote.auth_state().await, AuthState::SignedIn(somebody()));
    assert_eq!(asked.elapsed(), Duration::from_secs(6));
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn never_heard_and_not_to_be_started_nobody_is_signed_in() {
    let start = || Err(std::io::ErrorKind::NotFound.into());
    let remote = RemoteProvider::started_by(manifest(), Arc::new(MemorySecrets::new()), start);
    // It could not be started: asked again at once it rests, and after
    // the rest it cannot be started either.
    let asked = Instant::now();
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(asked.elapsed(), Duration::ZERO);
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(asked.elapsed(), Duration::from_secs(10));

    // With a sign-in kept for the source, "nobody" would be wrong for
    // the whole session: it is a sign-in that nobody could confirm.
    let kept = Arc::new(MemorySecrets::new());
    kept.save("fake", "a token").await.unwrap();
    let remote = RemoteProvider::started_by(manifest(), kept, start);
    assert_eq!(remote.auth_state().await, AuthState::Expired);
}

#[tokio::test]
async fn a_sign_in_the_add_on_says_has_run_out_is_remembered_as_that() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    let id = add_on.called("auth_state").await;
    let signed_in = json!({"SignedIn": somebody()});
    add_on
        .say(&json!({"id": id, "ok": signed_in}).to_string())
        .await;
    assert_eq!(asking.await.unwrap(), AuthState::SignedIn(somebody()));

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    let id = add_on.called("home").await;
    add_on
        .say(&json!({"id": id, "err": "AuthExpired"}).to_string())
        .await;
    assert_eq!(asking.await.unwrap(), Err(ProviderError::AuthExpired));

    // The add-on goes, and what is answered is what it last said.
    drop(add_on);
    assert_eq!(remote.auth_state().await, AuthState::Expired);
}
