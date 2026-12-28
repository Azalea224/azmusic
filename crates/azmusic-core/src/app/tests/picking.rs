// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of a source that is signed in to by picking from what it finds,
//! and of what a source says about its sign-in, its library and its
//! categories.

use std::sync::atomic::{AtomicUsize, Ordering};

use azmusic_provider::{Needed, ServerSignIn, SignInChoice, SourceKind};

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
    assert_eq!(sources[0].kind, SourceKind::Service);
    assert_eq!(sources[0].account_streams, None);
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
    assert_eq!(sources[1].kind, SourceKind::Network);
    assert_eq!(sources[1].account_streams.as_deref(), Some("Asks as you."));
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

/// A source with a sign-in that is kept, as YouTube Music has: asked who
/// is signed in while there is no network it says nobody, and it takes
/// the sign-in up the next time it is asked. With none `kept` it goes on
/// saying nobody.
struct NotYet {
    network: Arc<std::sync::atomic::AtomicBool>,
    kept: bool,
    asked_who: Arc<AtomicUsize>,
    /// How many more times taking the sign-in up fails though there is a
    /// network, as on one that comes and goes.
    fails: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for NotYet {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("notyet").expect("an id"))
    }

    fn display_name(&self) -> &str {
        "Not yet"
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
        let there = self.network.load(Ordering::SeqCst);
        let failed = there
            && self
                .fails
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
        if self.kept && there && !failed {
            AuthState::SignedIn(Account {
                name: "Attic".into(),
                avatar_url: None,
                premium: None,
            })
        } else {
            AuthState::SignedOut
        }
    }

    async fn home(&self) -> Result<azmusic_model::Page, ProviderError> {
        if self.network.load(Ordering::SeqCst) {
            Ok(azmusic_model::Page::default())
        } else {
            Err(ProviderError::Network("no network".into()))
        }
    }
}

/// That source on show beside the made-up one, started with no network,
/// with what brings the network and what counts how often it was asked
/// who is signed in.
async fn started_too_early(
    kept: bool,
) -> (App, Arc<std::sync::atomic::AtomicBool>, Arc<AtomicUsize>) {
    started_too_early_and_failing(kept, 0).await
}

/// The same, where taking the sign-in up then fails so many times more.
async fn started_too_early_and_failing(
    kept: bool,
    fails: usize,
) -> (App, Arc<std::sync::atomic::AtomicBool>, Arc<AtomicUsize>) {
    let network = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked_who = Arc::new(AtomicUsize::new(0));
    let provider = NotYet {
        network: network.clone(),
        kept,
        asked_who: asked_who.clone(),
        fails: Arc::new(AtomicUsize::new(fails)),
    };
    let app = App::new(
        [
            Arc::new(provider) as Arc<dyn Provider>,
            Arc::new(FakeProvider::new()),
        ],
        Arc::new(NullEngine::new()),
    );
    app.refresh_accounts().await;
    assert_eq!(app.account(&id("notyet")), AuthState::SignedOut);
    assert_eq!(asked_who.load(Ordering::SeqCst), 1);
    (app, network, asked_who)
}

async fn let_tasks_run() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_kept_sign_in_is_taken_up_once_there_is_a_network() {
    let source = id("notyet");
    // With a page asked for in vain first, and without one: the network
    // may be there by then, or the source not be opened until later.
    for in_vain in [true, false] {
        let (app, network, asked_who) = started_too_early(true).await;
        if in_vain {
            app.home(&source).await.expect_err("no network");
            let_tasks_run().await;
            assert_eq!(asked_who.load(Ordering::SeqCst), 1);
        }
        network.store(true, Ordering::SeqCst);
        let mut events = app.subscribe();
        app.home(&source).await.expect("a page");
        let_tasks_run().await;
        assert!(
            matches!(app.account(&source), AuthState::SignedIn(_)),
            "the sign-in that is kept was never asked about again (in vain first: {in_vain})"
        );
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(heard, [Event::AccountChanged(source.clone())]);

        // Signed in, it is asked no more, whatever the network does.
        for there in [true, false, true] {
            network.store(there, Ordering::SeqCst);
            let _ = app.home(&source).await;
            let_tasks_run().await;
        }
        assert_eq!(asked_who.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn a_kept_sign_in_that_fails_once_more_is_still_taken_up() {
    let source = id("notyet");
    for fails in [1, 2] {
        let (app, network, asked_who) = started_too_early_and_failing(true, fails).await;
        network.store(true, Ordering::SeqCst);
        for _ in 0..10 {
            app.home(&source).await.expect("a page");
            let_tasks_run().await;
        }
        assert!(
            matches!(app.account(&source), AuthState::SignedIn(_)),
            "signed out for good after {fails} more failures"
        );
        // And then it is asked no more.
        assert_eq!(asked_who.load(Ordering::SeqCst), 2 + fails);
    }
}

#[tokio::test]
async fn many_answers_at_once_are_one_reason_to_ask() {
    let source = id("notyet");
    let (app, network, asked_who) = started_too_early(false).await;
    network.store(true, Ordering::SeqCst);
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let (app, source) = (app.clone(), source.clone());
        all.spawn(async move { app.home(&source).await.map(drop) });
    }
    while all.join_next().await.is_some() {}
    let_tasks_run().await;
    assert_eq!(asked_who.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_source_with_nobody_signed_in_is_not_asked_who_is_at_every_answer() {
    let source = id("notyet");
    let (app, network, asked_who) = started_too_early(false).await;
    network.store(true, Ordering::SeqCst);
    for _ in 0..10 {
        app.home(&source).await.expect("a page");
        let_tasks_run().await;
    }
    assert_eq!(asked_who.load(Ordering::SeqCst), 4, "a few times at most");

    // Out of reach for a while, a sign-in may be what was missed.
    network.store(false, Ordering::SeqCst);
    for _ in 0..2 {
        app.home(&source).await.expect_err("no network");
    }
    network.store(true, Ordering::SeqCst);
    for _ in 0..10 {
        app.home(&source).await.expect("a page");
        let_tasks_run().await;
    }
    assert_eq!(asked_who.load(Ordering::SeqCst), 7);

    // An answer that comes once the source is off is no reason to ask.
    network.store(false, Ordering::SeqCst);
    app.home(&source).await.expect_err("no network");
    network.store(true, Ordering::SeqCst);
    for (name, on) in [("fake", true), ("notyet", false)] {
        app.dispatch(Command::SetSourceEnabled {
            provider: id(name),
            on,
        })
        .await
        .unwrap();
    }
    app.home(&source).await.expect("a page");
    let_tasks_run().await;
    assert_eq!(asked_who.load(Ordering::SeqCst), 7);
}
