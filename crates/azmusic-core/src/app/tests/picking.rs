// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of a source that is signed in to by picking from what it finds,
//! and of what a source says about its sign-in, its library and its
//! categories.

use std::sync::atomic::{AtomicUsize, Ordering};

use azmusic_provider::{Needed, ServerSignIn, SignInChoice};

use super::*;

/// A source of servers on the user's network, made up. A look finds
/// one, and counts.
#[derive(Default)]
struct Servers {
    looks: Arc<AtomicUsize>,
    notice: Option<String>,
}

const ATTIC: &str = "uuid:attic";

#[async_trait::async_trait]
impl Provider for Servers {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("servers").expect("an id"))
    }

    fn display_name(&self) -> &str {
        "Servers"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Library)
    }

    fn notice(&self) -> Option<String> {
        self.notice.clone()
    }

    async fn playback(
        &self,
        _track: &TrackId,
        _options: &ResolveOptions,
    ) -> Result<Playback, ProviderError> {
        Err(ProviderError::Unplayable("nothing plays here".into()))
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Pick, SignInMethod::Server]
    }

    fn server_sign_in(&self) -> ServerSignIn {
        ServerSignIn {
            user: Needed::Unused,
            password: Needed::Unused,
            password_kept: false,
        }
    }

    async fn sign_in_choices(&self) -> Result<Vec<SignInChoice>, ProviderError> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        Ok(vec![SignInChoice {
            id: ATTIC.into(),
            name: "Attic".into(),
            detail: "http://192.168.1.20:8200/rootDesc.xml".into(),
        }])
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account, ProviderError> {
        match credentials {
            Credentials::Choice(id) if id == ATTIC => Ok(Account {
                name: "Attic".into(),
                avatar_url: None,
                premium: None,
            }),
            _ => Err(ProviderError::Other("That server was not found.".into())),
        }
    }

    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![LibrarySection::Albums, LibrarySection::Tracks]
    }

    fn categories_name(&self) -> Option<String> {
        Some("Folders".into())
    }
}

/// The made-up service, which is on, and the servers, which are off.
fn with_servers(servers: Servers) -> App {
    let app = App::new(
        [
            Arc::new(FakeProvider::new()) as Arc<dyn Provider>,
            Arc::new(servers) as Arc<dyn Provider>,
        ],
        Arc::new(NullEngine::new()),
    );
    app.set_delays(Duration::ZERO, Duration::ZERO);
    app
}

fn switch(on: bool) -> Command {
    Command::SetSourceEnabled {
        provider: id("servers"),
        on,
    }
}

#[tokio::test]
async fn a_source_says_how_it_is_signed_in_to_what_its_library_has_and_what_its_rows_are() {
    let app = with_servers(Servers::default());
    let sources = app.sources();

    // One that says nothing: a server with accounts would give a user
    // name, every part of a library is its to have, and its categories
    // are moods and genres.
    assert_eq!(sources[0].server, ServerSignIn::default());
    assert_eq!(sources[0].library, LibrarySection::ALL);
    assert_eq!(sources[0].categories, None);
    assert_eq!(app.categories_name(&id("fake")), None);
    assert_eq!(app.library_sections(&id("fake")), LibrarySection::ALL);

    // And one that says: also while it is off, since saying asks nothing.
    assert!(!sources[1].on);
    assert_eq!(
        sources[1].sign_in,
        [SignInMethod::Pick, SignInMethod::Server]
    );
    assert_eq!(sources[1].server.user, Needed::Unused);
    assert_eq!(sources[1].server.password, Needed::Unused);
    assert!(!sources[1].server.password_kept);
    assert_eq!(
        sources[1].library,
        [LibrarySection::Albums, LibrarySection::Tracks]
    );
    assert_eq!(sources[1].categories.as_deref(), Some("Folders"));
    assert_eq!(
        app.categories_name(&id("servers")).as_deref(),
        Some("Folders")
    );
    assert_eq!(
        app.library_sections(&id("servers")),
        [LibrarySection::Albums, LibrarySection::Tracks]
    );

    // A source there is none of has neither.
    assert_eq!(app.categories_name(&id("nowhere")), None);
    assert!(app.library_sections(&id("nowhere")).is_empty());
}

#[tokio::test]
async fn a_look_for_what_to_sign_in_to_is_made_only_when_asked_and_only_of_a_source_that_is_on() {
    let looks = Arc::new(AtomicUsize::new(0));
    let app = with_servers(Servers {
        looks: looks.clone(),
        notice: None,
    });
    let looked = || looks.load(Ordering::SeqCst);

    // Off: it is asked nothing, in words that say what to do.
    let off = app.sign_in_choices(&id("servers")).await;
    let off = off.expect_err("it is off");
    assert!(matches!(&off, CoreError::SourceOff(name) if name == "Servers"));
    assert_eq!(
        off.to_string(),
        "Servers is switched off: switch it on in the settings first."
    );
    assert_eq!(looked(), 0);

    // Everything azmusic does by itself as it starts, and switching the
    // source on, looks for nothing.
    app.refresh_accounts().await;
    app.check_requirements().await;
    app.dispatch(switch(true)).await.unwrap();
    app.dispatch(Command::SetCurrentSource(id("servers")))
        .await
        .unwrap();
    app.refresh_accounts().await;
    app.check_requirements().await;
    let _ = app.sources();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(looked(), 0, "a look was made that nobody asked for");

    // One look for each time it is asked.
    let found = app.sign_in_choices(&id("servers")).await.expect("a look");
    assert_eq!(looked(), 1);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Attic");
    app.sign_in_choices(&id("servers")).await.expect("a look");
    assert_eq!(looked(), 2);

    // What was found is given back to sign in, and that looks no more.
    let wrong = app
        .dispatch(Command::SignIn {
            provider: id("servers"),
            credentials: Credentials::Choice("uuid:nobody".into()),
        })
        .await;
    assert!(wrong.is_err());
    assert_eq!(app.account(&id("servers")), AuthState::SignedOut);
    app.dispatch(Command::SignIn {
        provider: id("servers"),
        credentials: Credentials::Choice(found[0].id.clone()),
    })
    .await
    .expect("it was found");
    let AuthState::SignedIn(account) = app.account(&id("servers")) else {
        panic!("the server picked is the one signed in to");
    };
    assert_eq!(account.name, "Attic");
    assert_eq!(looked(), 2);

    // Switched off again, it is asked nothing again.
    app.dispatch(switch(false)).await.unwrap();
    assert!(matches!(
        app.sign_in_choices(&id("servers")).await,
        Err(CoreError::SourceOff(_))
    ));
    assert_eq!(looked(), 2);
}

#[tokio::test]
async fn a_source_that_is_not_picked_from_or_not_agreed_to_is_not_asked_to_look() {
    // The made-up service is on, and is signed in to in other ways.
    let app = with_servers(Servers::default());
    let fake = app.sign_in_choices(&id("fake")).await;
    assert!(
        matches!(
            fake,
            Err(CoreError::Provider(ProviderError::Unsupported(
                Capability::Auth
            )))
        ),
        "{fake:?}"
    );
    assert!(matches!(
        app.sign_in_choices(&id("nowhere")).await,
        Err(CoreError::UnknownProvider(_))
    ));

    // One with a notice nobody agreed to is asked nothing whatever the
    // settings name.
    let looks = Arc::new(AtomicUsize::new(0));
    let app = with_servers(Servers {
        looks: looks.clone(),
        notice: Some("It searches your network.".into()),
    });
    app.dispatch(switch(true)).await.unwrap();
    assert!(matches!(
        app.sign_in_choices(&id("servers")).await,
        Err(CoreError::NotAgreed(_))
    ));
    assert_eq!(looks.load(Ordering::SeqCst), 0);
}

/// A server that is away for a while: it then says its sign-in is over,
/// and afterwards that it is good again, without anyone signing in.
struct Away {
    away: Arc<std::sync::atomic::AtomicBool>,
    asked_who: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for Away {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("away").expect("an id"))
    }

    fn display_name(&self) -> &str {
        "Away"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
    }

    async fn playback(
        &self,
        _track: &TrackId,
        _options: &ResolveOptions,
    ) -> Result<Playback, ProviderError> {
        Err(ProviderError::Unplayable("nothing plays here".into()))
    }

    async fn auth_state(&self) -> AuthState {
        self.asked_who.fetch_add(1, Ordering::SeqCst);
        if self.away.load(Ordering::SeqCst) {
            AuthState::Expired
        } else {
            AuthState::SignedIn(Account {
                name: "Attic".into(),
                avatar_url: None,
                premium: None,
            })
        }
    }

    async fn home(&self) -> Result<azmusic_model::Page, ProviderError> {
        if self.away.load(Ordering::SeqCst) {
            Err(ProviderError::AuthExpired)
        } else {
            Ok(azmusic_model::Page::default())
        }
    }
}

#[tokio::test]
async fn a_sign_in_a_source_finds_good_again_is_shown_as_good_again() {
    let away = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked_who = Arc::new(AtomicUsize::new(0));
    let provider = Away {
        away: away.clone(),
        asked_who: asked_who.clone(),
    };
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );
    let source = id("away");
    let settle = || async {
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
    };
    app.refresh_accounts().await;
    assert!(matches!(app.account(&source), AuthState::SignedIn(_)));
    assert_eq!(asked_who.load(Ordering::SeqCst), 1);

    // While all is well an answer is no reason to ask who is signed in.
    app.home(&source).await.expect("a page");
    settle().await;
    assert_eq!(asked_who.load(Ordering::SeqCst), 1);

    away.store(true, Ordering::SeqCst);
    app.home(&source).await.expect_err("it is away");
    app.home(&source).await.expect_err("it is away");
    settle().await;
    assert_eq!(app.account(&source), AuthState::Expired);
    assert_eq!(asked_who.load(Ordering::SeqCst), 1);

    // Back, it answers, and is asked once who is signed in.
    away.store(false, Ordering::SeqCst);
    let mut events = app.subscribe();
    app.home(&source).await.expect("a page");
    settle().await;
    assert!(matches!(app.account(&source), AuthState::SignedIn(_)));
    assert_eq!(asked_who.load(Ordering::SeqCst), 2);
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(heard, [Event::AccountChanged(source.clone())]);
    app.home(&source).await.expect("a page");
    app.home(&source).await.expect("a page");
    settle().await;
    assert_eq!(
        asked_who.load(Ordering::SeqCst),
        2,
        "and not at every answer"
    );
}
