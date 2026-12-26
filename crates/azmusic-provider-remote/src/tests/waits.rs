// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How long an add-on is waited for, what becomes of a call that is
//! late, and what of a program that is stuck.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use azmusic_model::Page;
use azmusic_provider::{
    Account, AuthState, MemorySecrets, Provider, ProviderError, ResolveOptions, SaveTarget,
    SecretStore,
};
use serde_json::json;
use tokio::time::{Instant, sleep};

use super::flood::Gated;
use super::off::settle;
use super::{ByHand, Restarted, Stuck, by_hand, by_hand_with, restarted_with, until};

const MINUTE: Duration = Duration::from_secs(60);

fn late() -> ProviderError {
    ProviderError::Other("The Fake Music add-on did not answer in time.".into())
}

fn stopped() -> ProviderError {
    ProviderError::Other("The Fake Music add-on stopped before it answered.".into())
}

fn a_page(title: &str) -> serde_json::Value {
    json!({"title": title, "shelves": []})
}

fn somebody() -> Account {
    Account {
        name: "Somebody".into(),
        avatar_url: None,
        premium: None,
    }
}

/// Whether azmusic has ended the link: nothing more comes from it.
async fn ended(add_on: &mut ByHand) -> bool {
    add_on.lines.next_line().await.unwrap().is_none()
}

#[tokio::test(start_paused = true)]
async fn a_call_that_is_late_fails_by_itself_and_the_program_lives() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let began = Instant::now();
    let home = {
        let remote = remote.clone();
        tokio::spawn(async move { (remote.home().await, began.elapsed()) })
    };
    let home_id = add_on.called("home").await;
    // The program is there: it says what it is, and no more for now.
    add_on.say(r#"{"hello": {"capabilities": ["home"]}}"#).await;

    // A minute on, something else is asked.
    sleep(MINUTE).await;
    let explore = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.explore().await })
    };
    let explore_id = add_on.called("explore").await;

    // The first runs out of time, alone, and the add-on is told that
    // its answer is no longer wanted.
    let (answer, waited) = home.await.unwrap();
    assert_eq!(answer, Err(late()));
    assert_eq!(waited, 2 * MINUTE);
    assert_eq!(add_on.hear().await, json!({"cancel": home_id}));

    // The other is answered, in its own time.
    sleep(Duration::from_secs(30)).await;
    assert!(!explore.is_finished());
    add_on
        .say(&json!({"id": explore_id, "ok": a_page("Explore")}).to_string())
        .await;
    let page: Page = explore.await.unwrap().expect("it was answered");
    assert_eq!(page.title, "Explore");

    // And so is whatever is asked after: the program was never ended.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_out().await })
    };
    let id = add_on.called("sign_out").await;
    add_on.say(&json!({"id": id, "ok": null}).to_string()).await;
    assert_eq!(asking.await.unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn a_program_that_says_nothing_while_a_call_waits_its_whole_time_is_ended() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    // It worked once: it said what it is and answered.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_out().await })
    };
    let id = add_on.called("sign_out").await;
    add_on.say(r#"{"hello": {"capabilities": ["home"]}}"#).await;
    add_on.say(&json!({"id": id, "ok": null}).to_string()).await;
    assert_eq!(asking.await.unwrap(), Ok(()));

    // An hour with nothing asked is no silence.
    sleep(60 * MINUTE).await;

    // Something waits that this end sets no limit to, and then a call
    // is asked that nothing at all comes back for.
    let saving = {
        let remote = remote.clone();
        tokio::spawn(async move {
            let track = azmusic_provider::testkit::FakeProvider::new().tracks()[0].clone();
            let target = SaveTarget::new("/nowhere", "abc").unwrap();
            remote
                .save(&track, &target, &ResolveOptions::default())
                .await
        })
    };
    add_on.called("save").await;
    sleep(10 * MINUTE).await;
    assert!(!saving.is_finished(), "a save is not held to a time");
    let began = Instant::now();
    let home = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    add_on.called("home").await;
    assert_eq!(home.await.unwrap(), Err(late()));
    assert_eq!(began.elapsed(), 2 * MINUTE);

    // Not told that the answer is no longer wanted: ended, and what
    // else waited for it with it.
    assert!(ended(&mut add_on).await);
    assert_eq!(saving.await.unwrap(), Err(stopped()));
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_is_stuck_is_ended_and_started_afresh() {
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
            let target = SaveTarget::new("/nowhere", "abc").unwrap();
            let options = ResolveOptions::default();
            remote.save(&track, &target, &options).await
        })
    };
    // Its home page never comes, and nothing else does either.
    assert_eq!(remote.home().await, Err(late()));
    // The link was closed: the add-on's end saw it and ended, and what
    // else waited failed in words.
    let first = serving.lock().unwrap().remove(0);
    assert!(matches!(first.await, Ok(Ok(()))));
    until("the add-on to drop the call", || {
        stuck.given_up.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(saving.await.unwrap(), Err(stopped()));

    // It was started long ago, so the next thing asked starts it again
    // at once.
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn who_is_signed_in_and_what_is_needed_are_waited_for_as_long_as_anything() {
    // An add-on that asks its service who is signed in, on a slow
    // network: a minute and a half.
    let (remote, mut add_on) = by_hand();
    let began = Instant::now();
    let asking = tokio::spawn(async move {
        let state = remote.auth_state().await;
        (remote, state, began.elapsed())
    });
    let id = add_on.called("auth_state").await;
    sleep(90 * Duration::from_secs(1)).await;
    add_on
        .say(&json!({"id": id, "ok": {"SignedIn": somebody()}}).to_string())
        .await;
    let (remote, state, waited) = asking.await.unwrap();
    assert_eq!(state, AuthState::SignedIn(somebody()));
    assert_eq!(waited, Duration::from_secs(90));

    // And one that runs programs to see what is there.
    let began = Instant::now();
    let asking = tokio::spawn(async move { (remote.requirements().await, began.elapsed()) });
    let id = add_on.called("requirements").await;
    sleep(Duration::from_secs(30)).await;
    add_on.say(&json!({"id": id, "ok": []}).to_string()).await;
    assert_eq!(asking.await.unwrap(), (vec![], Duration::from_secs(30)));
}

#[tokio::test(start_paused = true)]
async fn a_keyring_the_user_takes_long_to_unlock_is_not_the_programs_silence() {
    // The store is the desktop's keyring, locked: it shows its prompt
    // and answers when the user has typed.
    let store = Gated::new();
    store.kept.save("fake", "a token").await.unwrap();
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let began = Instant::now();
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    let id = add_on.called("auth_state").await;
    // The add-on answers from its secret, which azmusic keeps.
    sleep(Duration::from_secs(1)).await;
    add_on.say(r#"{"ask": 1, "secret": {"get": null}}"#).await;
    settle().await;
    assert_eq!(store.asked.load(Ordering::SeqCst), 1);

    // Four minutes, which is twice what a call is given.
    sleep(4 * MINUTE).await;
    settle().await;
    assert!(!asking.is_finished(), "the call was given up");
    store.gate.add_permits(1);
    assert_eq!(
        add_on.hear().await,
        json!({"answer": 1, "ok": "a token"}),
        "the program was ended, or told that its answer is not wanted"
    );

    // From here on it is the program's time again: it has what is left
    // of its two minutes, and uses nearly all of it.
    sleep(Duration::from_secs(118)).await;
    assert!(!asking.is_finished());
    add_on
        .say(&json!({"id": id, "ok": {"SignedIn": somebody()}}).to_string())
        .await;
    assert_eq!(asking.await.unwrap(), AuthState::SignedIn(somebody()));
    assert_eq!(began.elapsed(), 4 * MINUTE + Duration::from_secs(119));

    // Left to itself after that, it has no more than its own time.
    let began = Instant::now();
    let asking = tokio::spawn(async move { remote.home().await });
    add_on.called("home").await;
    assert_eq!(asking.await.unwrap(), Err(late()));
    assert_eq!(began.elapsed(), 2 * MINUTE);
}

#[tokio::test(start_paused = true)]
async fn what_the_program_answered_while_the_link_was_not_read_is_not_taken_for_silence() {
    // The store does not answer, and more is asked about the secret
    // than may wait: azmusic stops reading the link.
    let store = Gated::new();
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let began = Instant::now();
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    let id = add_on.called("home").await;
    for ask in 0..8 {
        add_on
            .say(&json!({"ask": ask, "secret": {"get": null}}).to_string())
            .await;
    }
    // The answer is given at once, and lies behind them unread.
    add_on
        .say(&json!({"id": id, "ok": a_page("Home")}).to_string())
        .await;
    settle().await;
    assert_eq!(store.asked.load(Ordering::SeqCst), 1);

    // For longer than a call is given: it is azmusic that is waited
    // for, so the call is neither late nor the program stuck.
    sleep(4 * MINUTE).await;
    settle().await;
    assert!(!asking.is_finished(), "the call was given up");

    // The store answers, the link is read again, and the answer that
    // was there all along is heard.
    store.gate.add_permits(8);
    let page: Page = asking.await.unwrap().expect("it was answered");
    assert_eq!(page.title, "Home");
    assert_eq!(began.elapsed(), 4 * MINUTE);
    for ask in 0..8 {
        assert_eq!(add_on.hear().await, json!({"answer": ask, "ok": null}));
    }
}

#[tokio::test(start_paused = true)]
async fn a_store_that_never_answers_holds_a_call_up_for_five_minutes_more_and_ends_nothing() {
    let store = Gated::new();
    let (remote, mut add_on) = by_hand_with(store.clone());
    let remote = Arc::new(remote);
    let began = Instant::now();
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    let home = add_on.called("home").await;
    add_on.say(r#"{"ask": 1, "secret": {"get": null}}"#).await;
    assert_eq!(asking.await.unwrap(), Err(late()));
    assert_eq!(began.elapsed(), 7 * MINUTE);
    // The program did nothing wrong, and is told only that this answer
    // is no longer wanted.
    assert_eq!(add_on.hear().await, json!({"cancel": home}));

    // The same for a call that only waits, with nothing said after it
    // was asked: it is azmusic's store that holds the link up.
    let began = Instant::now();
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.explore().await })
    };
    let explore = add_on.called("explore").await;
    assert_eq!(asking.await.unwrap(), Err(late()));
    assert_eq!(began.elapsed(), 7 * MINUTE);
    assert_eq!(add_on.hear().await, json!({"cancel": explore}));
}

#[tokio::test(start_paused = true)]
async fn late_with_who_is_signed_in_the_add_on_is_asked_once_more() {
    let (remote, mut add_on) = by_hand();
    let began = Instant::now();
    let asking = tokio::spawn(async move { remote.auth_state().await });
    let first = add_on.called("auth_state").await;
    add_on.say(r#"{"hello": {"capabilities": ["auth"]}}"#).await;
    // Two minutes pass. Not "nobody" for the rest of the session: the
    // program is alive, and is asked again.
    assert_eq!(add_on.hear().await, json!({"cancel": first}));
    assert_eq!(began.elapsed(), 2 * MINUTE);
    let second = add_on.called("auth_state").await;
    sleep(MINUTE).await;
    add_on
        .say(&json!({"id": second, "ok": {"SignedIn": somebody()}}).to_string())
        .await;
    assert_eq!(asking.await.unwrap(), AuthState::SignedIn(somebody()));
    assert_eq!(began.elapsed(), 3 * MINUTE);
}

#[tokio::test(start_paused = true)]
async fn never_told_who_is_signed_in_azmusic_goes_by_what_it_keeps_for_the_source() {
    // A program that never says anything, and that cannot be started a
    // second time. Nothing is kept: nobody is signed in, which is then
    // right.
    let (remote, mut add_on) = by_hand_with(Arc::new(MemorySecrets::new()));
    let began = Instant::now();
    let asking = tokio::spawn(async move { remote.auth_state().await });
    add_on.called("auth_state").await;
    assert_eq!(asking.await.unwrap(), AuthState::SignedOut);
    // Stuck, it was ended; there is no starting this one again.
    assert_eq!(began.elapsed(), 2 * MINUTE);
    assert!(ended(&mut add_on).await);

    // A sign-in is kept: not "nobody", but a sign-in nobody confirmed.
    let kept = Arc::new(MemorySecrets::new());
    kept.save("fake", "a token").await.unwrap();
    let (remote, mut add_on) = by_hand_with(kept.clone());
    let remote = Arc::new(remote);
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    add_on.called("auth_state").await;
    assert_eq!(asking.await.unwrap(), AuthState::Expired);
    assert!(ended(&mut add_on).await);
    // A guess, and not kept as something heard: asked again with the
    // sign-in gone, the answer follows the store.
    kept.clear("fake").await.unwrap();
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    // And nothing of the secret is in what is answered.
    assert_eq!(kept.load("fake").await, Ok(None));
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_the_user_never_finished_in_the_browser_ends_nothing() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let ask = |remote: Arc<crate::RemoteProvider>| {
        tokio::spawn(async move { remote.sign_in_link().await })
    };
    let asking = ask(remote.clone());
    let id = add_on.called("sign_in_link").await;
    let link = json!({
        "url": "https://fake.example/link", "code": "ABCD",
        "expires_in": {"secs": 600, "nanos": 0}
    });
    add_on.say(&json!({"id": id, "ok": link}).to_string()).await;
    asking.await.unwrap().expect("a link to sign in at");

    // The user is sent to the browser, and something else is under
    // way meanwhile: a save, which the program is working on.
    let began = Instant::now();
    let signing_in = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_in(azmusic_provider::Credentials::Link).await })
    };
    let sign_in = add_on.called("sign_in").await;
    let saving = {
        let remote = remote.clone();
        tokio::spawn(async move {
            let track = azmusic_provider::testkit::FakeProvider::new().tracks()[0].clone();
            let target = SaveTarget::new("/nowhere", "abc").unwrap();
            remote
                .save(&track, &target, &ResolveOptions::default())
                .await
        })
    };
    add_on.called("save").await;

    // They never finish. The program has said nothing in the ten
    // minutes, having nothing to say, and that is no fault of its own:
    // the sign-in fails by itself, and the add-on is told.
    assert_eq!(signing_in.await.unwrap(), Err(late()));
    assert_eq!(began.elapsed(), 10 * MINUTE);
    assert_eq!(add_on.hear().await, json!({"cancel": sign_in}));
    settle().await;
    assert!(!saving.is_finished(), "the save went with it");

    // And the program is there for what is asked next.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_out().await })
    };
    let id = add_on.called("sign_out").await;
    add_on.say(&json!({"id": id, "ok": null}).to_string()).await;
    assert_eq!(asking.await.unwrap(), Ok(()));
    assert!(!saving.is_finished());
}

/// Has the user sent to the browser with a link that lasts `lasts`, and
/// waits for them. Also the number of the call that does.
pub(super) async fn signing_in(
    remote: &Arc<crate::RemoteProvider>,
    add_on: &mut ByHand,
    lasts: Duration,
) -> (tokio::task::JoinHandle<Result<Account, ProviderError>>, u64) {
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_in_link().await })
    };
    let id = add_on.called("sign_in_link").await;
    let link = json!({
        "url": "https://fake.example/link", "code": "ABCD",
        "expires_in": {"secs": lasts.as_secs(), "nanos": 0}
    });
    add_on.say(&json!({"id": id, "ok": link}).to_string()).await;
    asking.await.unwrap().expect("a link to sign in at");
    let signing_in = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_in(azmusic_provider::Credentials::Link).await })
    };
    let id = add_on.called("sign_in").await;
    (signing_in, id)
}

fn asking_home(
    remote: &Arc<crate::RemoteProvider>,
) -> tokio::task::JoinHandle<Result<Page, ProviderError>> {
    let remote = remote.clone();
    tokio::spawn(async move { remote.home().await })
}

#[tokio::test(start_paused = true)]
async fn a_late_call_does_not_end_the_sign_in_the_user_is_finishing_in_the_browser() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let (signing_in, sign_in) = signing_in(&remote, &mut add_on, 10 * MINUTE).await;

    // Twice, something else is asked that nothing at all comes back
    // for. It fails by itself, and the add-on is told.
    for _ in 0..2 {
        let began = Instant::now();
        let home = asking_home(&remote);
        let id = add_on.called("home").await;
        assert_eq!(home.await.unwrap(), Err(late()));
        assert_eq!(began.elapsed(), 2 * MINUTE);
        assert!(!signing_in.is_finished(), "the sign-in went with it");
        assert_eq!(add_on.hear().await, json!({"cancel": id}));
    }

    // The user finishes, and is signed in.
    add_on
        .say(&json!({"id": sign_in, "ok": somebody()}).to_string())
        .await;
    assert_eq!(signing_in.await.unwrap(), Ok(somebody()));
}

#[tokio::test(start_paused = true)]
async fn once_nobody_signs_in_any_more_a_silent_program_is_ended_as_before() {
    // The sign-in was given up, as when its dialog is closed, while
    // something else was waited for already.
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let (waiting, sign_in) = signing_in(&remote, &mut add_on, 10 * MINUTE).await;
    let home = asking_home(&remote);
    add_on.called("home").await;
    sleep(MINUTE).await;
    waiting.abort();
    assert_eq!(add_on.hear().await, json!({"cancel": sign_in}));
    assert_eq!(home.await.unwrap(), Err(late()));
    assert!(ended(&mut add_on).await);

    // The user finished, and the program says nothing after that.
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let (waiting, sign_in) = signing_in(&remote, &mut add_on, 10 * MINUTE).await;
    add_on
        .say(&json!({"id": sign_in, "ok": somebody()}).to_string())
        .await;
    assert_eq!(waiting.await.unwrap(), Ok(somebody()));
    let home = asking_home(&remote);
    add_on.called("home").await;
    assert_eq!(home.await.unwrap(), Err(late()));
    assert!(ended(&mut add_on).await);
}

#[tokio::test(start_paused = true)]
async fn a_program_that_hangs_under_a_sign_in_outlives_it_by_two_minutes_at_most() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    // The longest there is, whatever the add-on says its link lasts.
    let began = Instant::now();
    let (waiting, _) = signing_in(&remote, &mut add_on, 600 * MINUTE).await;
    sleep(Duration::from_secs(1)).await;
    // It never says anything again, while one thing after another is
    // asked of it.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { while remote.home().await == Err(late()) {} })
    };
    while !ended(&mut add_on).await {}
    assert_eq!(waiting.await.unwrap(), Err(late()));
    // The call that was under way as the sign-in ran out ended it.
    assert_eq!(began.elapsed(), 30 * MINUTE + Duration::from_secs(1));
    asking.await.unwrap();
}
