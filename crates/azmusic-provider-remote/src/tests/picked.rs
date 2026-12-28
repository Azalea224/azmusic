// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a source says of its sign-in, its library and its categories,
//! and what it finds to sign in to, across the link.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use azmusic_model::{ProviderId, TrackId};
use azmusic_provider::{
    Account, AuthState, Capabilities, Capability, Credentials, LibrarySection, Needed, Playback,
    Provider, ProviderError, ResolveOptions, Result, ServerSignIn, SignInChoice, SignInMethod,
    SourceKind,
};
use serde_json::json;

use super::{ByHand, about, by_hand, ends, join, words};
use crate::Link;

/// A source of servers on the user's network, made up: it finds two,
/// and is signed in to by picking one or by an address.
#[derive(Default)]
struct Servers {
    looks: AtomicUsize,
}

impl Servers {
    const ID: &'static str = "uuid:attic";
}

#[async_trait]
impl Provider for Servers {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("fake").expect("an id"))
    }

    fn display_name(&self) -> &str {
        "Servers"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Library)
    }

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Pick, SignInMethod::Server]
    }

    fn server_sign_in(&self) -> ServerSignIn {
        ServerSignIn {
            user: Needed::Optional,
            password: Needed::Optional,
            password_kept: true,
        }
    }

    async fn sign_in_choices(&self) -> Result<Vec<SignInChoice>> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        Ok(vec![
            SignInChoice {
                id: Self::ID.into(),
                name: "Attic".into(),
                detail: "http://192.168.1.20:8200/rootDesc.xml".into(),
            },
            SignInChoice {
                id: "uuid:cellar".into(),
                name: "Cellar\u{1b}[2J".into(),
                detail: String::new(),
            },
        ])
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        match credentials {
            Credentials::Choice(id) if id == Self::ID => Ok(Account {
                name: "Attic".into(),
                avatar_url: None,
                premium: None,
            }),
            _ => Err(ProviderError::Other(
                "That server is not among the ones found.".into(),
            )),
        }
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Network
    }

    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![LibrarySection::Albums, LibrarySection::Tracks]
    }

    fn categories_name(&self) -> Option<String> {
        Some("Folders".into())
    }

    fn account_streams(&self) -> Option<String> {
        Some("Asks as you.".into())
    }
}

#[tokio::test]
async fn what_a_source_says_of_itself_and_what_it_finds_cross_the_link() {
    let servers = Arc::new(Servers::default());
    let joined = join_shared(servers.clone());
    let remote = &joined.remote;

    // Its file says none of it, so until its program has run it is a
    // server with accounts, every part of the library, moods and genres.
    assert_eq!(remote.server_sign_in(), ServerSignIn::default());
    assert_eq!(remote.library_sections(), LibrarySection::ALL);
    assert_eq!(remote.categories_name(), None);
    // It is an add-on, whatever the program's own provider is.
    assert_eq!(servers.kind(), SourceKind::Network);
    assert_eq!(remote.kind(), SourceKind::AddOn);
    // And nothing was looked for: describing a source searches nothing.
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(servers.looks.load(Ordering::SeqCst), 0);

    assert_eq!(
        remote.sign_in_methods(),
        [SignInMethod::Pick, SignInMethod::Server]
    );
    assert_eq!(remote.server_sign_in(), servers.server_sign_in());
    assert_eq!(remote.library_sections(), servers.library_sections());
    assert_eq!(remote.categories_name().as_deref(), Some("Folders"));
    // Its words would stand by a switch that is every source's: they
    // would have the user hand over what they say nothing of.
    assert_eq!(remote.account_streams(), None);

    // One look for each time it is asked, and what was found is plain.
    let found = remote.sign_in_choices().await.expect("it looked");
    assert_eq!(servers.looks.load(Ordering::SeqCst), 1);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, Servers::ID);
    assert_eq!(found[0].name, "Attic");
    assert_eq!(found[0].detail, "http://192.168.1.20:8200/rootDesc.xml");
    assert_eq!(found[1].name, "Cellar [2J");

    let refused = remote
        .sign_in(Credentials::Choice("uuid:nobody".into()))
        .await
        .expect_err("it was not among the ones found");
    assert_eq!(words(&refused), "That server is not among the ones found.");
    let account = remote
        .sign_in(Credentials::Choice(found[0].id.clone()))
        .await
        .expect("it was found");
    assert_eq!(account.name, "Attic");
    assert_eq!(servers.looks.load(Ordering::SeqCst), 1);
}

/// As `join`, for a provider the test keeps hold of.
fn join_shared(provider: Arc<Servers>) -> super::Joined {
    super::join_made(|_| provider)
}

#[tokio::test]
async fn an_add_on_from_before_picking_fails_in_words() {
    // azmusic's end by hand, speaking to an add-on that is served a
    // call it cannot read: a way to sign in it has never heard of, as
    // `Credentials::Choice` is to an add-on built before it, and then
    // a method it has never heard of.
    let (ours, (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    let serving = tokio::spawn(link.serve(Arc::new(super::made_up()), about()));
    let mut azmusic = ByHand::new(ours);
    assert!(azmusic.hear().await.get("hello").is_some());

    azmusic
        .say(
            &json!({"id": 1, "call": "sign_in", "args": {"credentials": {"ByThought": "x"}}})
                .to_string(),
        )
        .await;
    let answer = azmusic.hear().await;
    assert_eq!(answer["id"], 1);
    assert_eq!(
        answer["err"]["Other"],
        "this add-on does not know how to answer \"sign_in\""
    );

    azmusic
        .say(&json!({"id": 2, "call": "look_harder", "args": {}}).to_string())
        .await;
    let answer = azmusic.hear().await;
    assert_eq!(answer["id"], 2);
    assert_eq!(
        answer["err"]["Other"],
        "this add-on does not know how to answer \"look_harder\""
    );
    drop(azmusic);
    serving.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_add_on_that_does_not_know_the_call_is_passed_on_in_words() {
    // The add-on's end by hand: one that answers as an older one would.
    let (remote, mut add_on) = by_hand();
    let asking = tokio::spawn(async move { remote.sign_in_choices().await });
    let id = add_on.called("sign_in_choices").await;
    let said = "this add-on does not know how to answer \"sign_in_choices\"";
    add_on
        .say(&json!({"id": id, "err": {"Other": said}}).to_string())
        .await;
    let failed = asking.await.unwrap().expect_err("it does not know how");
    assert_eq!(words(&failed), said);
}

#[tokio::test]
async fn one_that_does_not_look_finds_nothing() {
    let joined = join(super::made_up());
    assert_eq!(joined.remote.sign_in_choices().await, Ok(Vec::new()));
    // It says every part there is, as it would without the link.
    assert_eq!(joined.remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(joined.remote.library_sections(), LibrarySection::ALL);
}
