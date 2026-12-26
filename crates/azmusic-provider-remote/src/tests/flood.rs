// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! An add-on that asks about its secret without end, or never reads
//! what it is sent.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_provider::{
    Credentials, MemorySecrets, Provider, ProviderError, SecretError, SecretStore,
};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use super::{ByHand, Keeper, by_hand_with, join_made, until};
use crate::wire::SECRET_LIMIT;

/// A store that keeps a secret only when it is let, and counts what it
/// was asked.
pub(super) struct Gated {
    pub(super) asked: AtomicUsize,
    pub(super) gate: Semaphore,
    pub(super) kept: MemorySecrets,
}

impl Gated {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            asked: AtomicUsize::new(0),
            gate: Semaphore::new(0),
            kept: MemorySecrets::new(),
        })
    }

    async fn let_through(&self) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.gate.acquire().await.expect("never closed").forget();
    }
}

#[async_trait]
impl SecretStore for Gated {
    fn place(&self) -> String {
        "behind a gate".into()
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.let_through().await;
        self.kept.load(key).await
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.let_through().await;
        self.kept.save(key, secret).await
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        self.let_through().await;
        self.kept.clear(key).await
    }
}

/// A link spoken by hand that has been begun: something was asked, which
/// is what starts one. The call is left unanswered.
async fn begun(
    secrets: Arc<dyn SecretStore>,
) -> (
    ByHand,
    tokio::task::JoinHandle<Result<azmusic_model::Page, ProviderError>>,
) {
    let (remote, mut add_on) = by_hand_with(secrets);
    let asking = tokio::spawn(async move { remote.home().await });
    add_on.called("home").await;
    (add_on, asking)
}

#[tokio::test]
async fn secrets_asked_to_be_kept_without_end_are_read_at_the_pace_of_the_store() {
    const ASKS: usize = 400;
    const SECRET: usize = 16 * 1024;
    let store = Gated::new();
    let (add_on, _asking) = begun(store.clone()).await;
    let ByHand { mut writer, lines } = add_on;

    let written = Arc::new(AtomicUsize::new(0));
    let flood = {
        let written = written.clone();
        tokio::spawn(async move {
            let secret = "s".repeat(SECRET);
            for ask in 0..ASKS {
                let mut line = json!({"ask": ask, "secret": {"set": secret}}).to_string();
                line.push('\n');
                writer.write_all(line.as_bytes()).await.unwrap();
                written.fetch_add(line.len(), Ordering::SeqCst);
            }
            writer
        })
    };

    // The store has the first and does not answer. A few more wait, and
    // the rest is not read: it stays the add-on's to hold.
    until("the store to be asked", || {
        store.asked.load(Ordering::SeqCst) == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(store.asked.load(Ordering::SeqCst), 1);
    assert!(!flood.is_finished());
    // What the link's two pipes hold, and the few that wait: far from
    // the six megabytes there are.
    let taken = written.load(Ordering::SeqCst);
    assert!(taken < 24 * SECRET, "{taken} bytes were taken");

    // Let, the store is asked each in its turn, and all are answered.
    store.gate.add_permits(ASKS);
    let _writer = flood.await.unwrap();
    until("every secret to be kept", || {
        store.asked.load(Ordering::SeqCst) == ASKS
    })
    .await;
    let mut add_on = ByHand {
        writer: _writer,
        lines,
    };
    for ask in 0..ASKS {
        assert_eq!(add_on.hear().await, json!({"answer": ask, "ok": null}));
    }
    assert_eq!(
        store
            .kept
            .load("fake")
            .await
            .map(|kept| kept.map(|s| s.len())),
        Ok(Some(SECRET))
    );
}

#[tokio::test]
async fn an_add_on_that_asks_and_never_reads_the_answers_is_ended() {
    let store = Arc::new(MemorySecrets::new());
    store.save("fake", &"s".repeat(32 * 1024)).await.unwrap();
    let (mut add_on, asking) = begun(store).await;

    // Every answer carries the secret, and none is read.
    for ask in 0..2000 {
        let line = json!({"ask": ask, "secret": {"get": null}}).to_string();
        // Refused once azmusic has given up on the link.
        if add_on.writer.write_all(line.as_bytes()).await.is_err()
            || add_on.writer.write_all(b"\n").await.is_err()
        {
            break;
        }
    }
    let error = tokio::time::timeout(Duration::from_secs(10), asking)
        .await
        .expect("the link was ended")
        .unwrap()
        .expect_err("nobody is left to answer");
    assert_eq!(
        error,
        ProviderError::Other("The Fake Music add-on stopped before it answered.".into())
    );
    // A few hundred answers were queued, not two thousand.
    let mut answers = 0;
    while let Ok(Some(_)) = add_on.lines.next_line().await {
        answers += 1;
    }
    assert!(answers < 300, "{answers} answers were sent");
}

#[tokio::test]
async fn a_secret_too_long_is_refused_at_azmusics_end() {
    let store = Arc::new(MemorySecrets::new());
    let (mut add_on, _asking) = begun(store.clone()).await;

    let long = "s".repeat(SECRET_LIMIT + 1);
    add_on
        .say(&json!({"ask": 1, "secret": {"set": long}}).to_string())
        .await;
    let answer = add_on.hear().await;
    assert_eq!(answer["answer"], 1);
    let why = answer["err"].as_str().expect("refused in words");
    assert!(why.contains("too long"), "{why}");
    assert_eq!(store.load("fake").await, Ok(None));

    // As long as it may be, it is kept.
    let longest = "s".repeat(SECRET_LIMIT);
    add_on
        .say(&json!({"ask": 2, "secret": {"set": longest}}).to_string())
        .await;
    assert_eq!(add_on.hear().await, json!({"answer": 2, "ok": null}));
    assert_eq!(store.load("fake").await, Ok(Some(longest)));
}

#[tokio::test]
async fn a_secret_too_long_is_refused_at_the_add_ons_end_before_it_is_sent() {
    let joined = join_made(|secrets| Arc::new(Keeper { secrets }));
    let token = Credentials::Token("t".repeat(SECRET_LIMIT + 1));
    let error = joined.remote.sign_in(token).await.unwrap_err();
    assert_eq!(
        error,
        ProviderError::Other("the sign-in is too long to keep".into())
    );
    assert_eq!(joined.secrets.load("fake").await, Ok(None));
    let token = Credentials::Token("t".repeat(SECRET_LIMIT));
    joined.remote.sign_in(token).await.expect("it signs in");
}
