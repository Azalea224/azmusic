// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Signing out of a source whose add-on cannot be asked to: azmusic
//! forgets the sign-in itself.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_provider::{
    AuthState, Credentials, MemorySecrets, Provider, ProviderError, SecretError, SecretStore,
};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

use super::flood::Gated;
use super::off::settle;
use super::waits::signing_in;
use super::{ByHand, Keeper, about, by_hand_with, ends, manifest};
use crate::host::{Reader, Writer};
use crate::{Link, RemoteProvider};

const MINUTE: Duration = Duration::from_secs(60);

/// A source whose add-on keeps its sign-in in azmusic's store, and can
/// be started only while `there` says so.
struct Kept {
    remote: Arc<RemoteProvider>,
    there: Arc<AtomicBool>,
    starts: Arc<AtomicUsize>,
    serving: Arc<std::sync::Mutex<Vec<JoinHandle<std::io::Result<()>>>>>,
}

fn kept_in(store: Arc<dyn SecretStore>, there: bool) -> Kept {
    let there = Arc::new(AtomicBool::new(there));
    let starts = Arc::new(AtomicUsize::new(0));
    let serving = Arc::new(std::sync::Mutex::new(Vec::new()));
    let start = {
        let (there, starts, serving) = (there.clone(), starts.clone(), serving.clone());
        move || {
            if !there.load(Ordering::SeqCst) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            starts.fetch_add(1, Ordering::SeqCst);
            let (ours, theirs) = ends();
            let link = Link::new(theirs.0, theirs.1);
            let keeper = Keeper {
                secrets: link.secrets(),
            };
            let add_on = tokio::spawn(link.serve(Arc::new(keeper), about()));
            serving.lock().unwrap().push(add_on);
            Ok((Box::new(ours.0) as Reader, Box::new(ours.1) as Writer))
        }
    };
    Kept {
        remote: Arc::new(RemoteProvider::started_by(manifest(), store, start)),
        there,
        starts,
        serving,
    }
}

async fn a_token() -> Arc<MemorySecrets> {
    let store = Arc::new(MemorySecrets::new());
    store.save("fake", "a token").await.unwrap();
    store.save("another", "not its own").await.unwrap();
    store
}

/// Asks for the sign-out while the test goes on.
fn signing_out(remote: &Arc<RemoteProvider>) -> JoinHandle<Result<(), ProviderError>> {
    let remote = remote.clone();
    tokio::spawn(async move { remote.sign_out().await })
}

/// Whether azmusic has ended the link: nothing more comes from it.
async fn ended(add_on: &mut ByHand) -> bool {
    add_on.lines.next_line().await.unwrap().is_none()
}

#[tokio::test(start_paused = true)]
async fn the_sign_in_of_a_program_that_cannot_be_started_is_forgotten() {
    let store = a_token().await;
    let source = kept_in(store.clone(), false);
    let remote = &source.remote;
    // Which is when the window offers to forget it.
    assert_eq!(remote.auth_state().await, AuthState::Expired);
    sleep(MINUTE).await;

    let began = Instant::now();
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(store.load("fake").await, Ok(None));
    // Only what is kept for this source.
    assert_eq!(
        store.load("another").await,
        Ok(Some("not its own".to_owned()))
    );
    // Asked straight after, as the core does: heard, and not a guess
    // that is waited for.
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(began.elapsed(), Duration::ZERO);
    // With nothing left to forget it works all the same.
    assert_eq!(remote.sign_out().await, Ok(()));

    // Installed again, the program finds no sign-in.
    source.there.store(true, Ordering::SeqCst);
    sleep(MINUTE).await;
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(source.starts.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn the_sign_in_of_a_program_that_rests_is_forgotten_and_not_found_when_it_is_back() {
    let store = a_token().await;
    let source = kept_in(store.clone(), true);
    let remote = &source.remote;
    assert!(matches!(remote.auth_state().await, AuthState::SignedIn(_)));
    source.serving.lock().unwrap()[0].abort();
    sleep(Duration::from_secs(1)).await;

    // Nothing is started for it and nothing waited for.
    let began = Instant::now();
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(began.elapsed(), Duration::ZERO);
    assert_eq!(source.starts.load(Ordering::SeqCst), 1);
    assert_eq!(store.load("fake").await, Ok(None));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);

    sleep(Duration::from_secs(10)).await;
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(source.starts.load(Ordering::SeqCst), 2);
    // And can be signed in to again.
    let token = Credentials::Token("a new one".into());
    remote.sign_in(token).await.expect("it signs in");
    assert_eq!(store.load("fake").await, Ok(Some("a new one".into())));
}

#[tokio::test(start_paused = true)]
async fn a_program_that_ends_or_says_nothing_under_a_sign_out_keeps_no_sign_in() {
    // It ends.
    let store = a_token().await;
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let asking = signing_out(&remote);
    add_on.called("sign_out").await;
    drop(add_on);
    assert_eq!(asking.await.unwrap(), Ok(()));
    assert_eq!(store.load("fake").await, Ok(None));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);

    // It says nothing for the whole of the call's time.
    let store = a_token().await;
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let began = Instant::now();
    let asking = signing_out(&remote);
    add_on.called("sign_out").await;
    assert_eq!(asking.await.unwrap(), Ok(()));
    assert_eq!(began.elapsed(), 2 * MINUTE);
    assert!(ended(&mut add_on).await);
    assert_eq!(store.load("fake").await, Ok(None));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_is_late_with_a_sign_out_does_not_bring_the_sign_in_back() {
    let store = a_token().await;
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let asking = signing_out(&remote);
    add_on.called("sign_out").await;
    // Alive, and so not stuck; but it does not answer, and as far as
    // anyone knows it still holds the sign-in it once read.
    add_on.say(r#"{"hello": {"capabilities": ["auth"]}}"#).await;
    assert_eq!(asking.await.unwrap(), Ok(()));
    assert_eq!(store.load("fake").await, Ok(None));

    // It is not left there to keep it again, as one does that renews
    // what it is signed in with.
    let set = json!({"ask": 1, "secret": {"set": "a token, renewed"}}).to_string() + "\n";
    let _ = add_on.writer.write_all(set.as_bytes()).await;
    settle().await;
    assert_eq!(store.load("fake").await, Ok(None));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
}

#[tokio::test(start_paused = true)]
async fn forgetting_the_sign_in_gives_up_one_that_waits_for_the_user_too() {
    // Or it would be kept a moment after everything was forgotten.
    let store = a_token().await;
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let (signing_in, _) = signing_in(&remote, &mut add_on, 10 * MINUTE).await;
    let asking = signing_out(&remote);
    add_on.called("sign_out").await;
    assert_eq!(asking.await.unwrap(), Ok(()));
    let stopped = "The Fake Music add-on stopped before it answered.";
    assert_eq!(
        signing_in.await.unwrap(),
        Err(ProviderError::Other(stopped.into()))
    );
    assert_eq!(store.load("fake").await, Ok(None));
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_answers_a_sign_out_with_an_error_keeps_its_sign_in() {
    let store = a_token().await;
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    for (said, state) in [
        (ProviderError::Other("Not now.".into()), None),
        (ProviderError::AuthExpired, Some(AuthState::Expired)),
    ] {
        let asking = signing_out(&remote);
        let id = add_on.called("sign_out").await;
        add_on
            .say(&json!({"id": id, "err": said}).to_string())
            .await;
        assert_eq!(asking.await.unwrap(), Err(said));
        assert_eq!(store.load("fake").await, Ok(Some("a token".into())));
        assert_eq!(remote.last_heard(), state);
    }
    // The program was not ended for it either.
    let asking = signing_out(&remote);
    let id = add_on.called("sign_out").await;
    add_on.say(&json!({"id": id, "ok": null}).to_string()).await;
    assert_eq!(asking.await.unwrap(), Ok(()));
    // What the add-on's own sign-out leaves in the store is its own to
    // say.
    assert_eq!(store.load("fake").await, Ok(Some("a token".into())));
}

/// A store that holds on to what it has, and says more than it should.
struct HoldsOn;

#[async_trait]
impl SecretStore for HoldsOn {
    fn place(&self) -> String {
        "a tight fist".into()
    }

    async fn load(&self, _: &str) -> Result<Option<String>, SecretError> {
        Ok(Some("a token".into()))
    }

    async fn save(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Ok(())
    }

    async fn clear(&self, _: &str) -> Result<(), SecretError> {
        Err(SecretError("a token cannot be removed".into()))
    }
}

fn not_forgotten() -> Result<(), ProviderError> {
    Err(ProviderError::Other(
        "The Fake Music add-on could not be asked to sign out, and azmusic could not remove the \
         sign-in it keeps for it."
            .into(),
    ))
}

#[tokio::test(start_paused = true)]
async fn a_store_that_does_not_forget_is_said_in_fixed_words_and_nobody_is_signed_out() {
    let source = kept_in(Arc::new(HoldsOn), false);
    assert_eq!(source.remote.sign_out().await, not_forgotten());
    assert_eq!(source.remote.last_heard(), None);
    assert_eq!(source.remote.auth_state().await, AuthState::Expired);

    // One that does not answer is not waited for without end.
    let store = Gated::new();
    let source = kept_in(store.clone(), false);
    let began = Instant::now();
    assert_eq!(source.remote.sign_out().await, not_forgotten());
    assert_eq!(began.elapsed(), 5 * MINUTE);
    assert_eq!(source.remote.last_heard(), None);
}

#[tokio::test(start_paused = true)]
async fn a_program_started_while_its_sign_in_is_being_forgotten_does_not_find_it() {
    // The store is a keyring that has the user asked first.
    let store = Gated::new();
    store.kept.save("fake", "a token").await.unwrap();
    let source = kept_in(store.clone(), false);
    let asking = signing_out(&source.remote);
    settle().await;
    assert_eq!(store.asked.load(Ordering::SeqCst), 1);

    // Meanwhile the program can be started again and asks for it.
    source.there.store(true, Ordering::SeqCst);
    sleep(Duration::from_secs(20)).await;
    let state = {
        let remote = source.remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    settle().await;
    assert_eq!(source.starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.asked.load(Ordering::SeqCst),
        1,
        "it was given what is being forgotten"
    );

    store.gate.add_permits(2);
    assert_eq!(asking.await.unwrap(), Ok(()));
    assert_eq!(state.await.unwrap(), AuthState::SignedOut);
    assert_eq!(store.kept.load("fake").await, Ok(None));
}
