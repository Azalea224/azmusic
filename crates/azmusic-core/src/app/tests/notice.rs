// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of a source that has something to agree to before it is switched
//! on, and of the list of add-ons that are not installed.

use super::*;

const WORDS: &str = "It is made up.\nNothing comes of it.\n";

/// The made-up service with a notice, somebody signed in to it, behind
/// [`Second`], which is on. The provider is a copy of the one the core
/// has, sharing what it keeps.
async fn with_notice() -> (App, FakeProvider) {
    let provider = FakeProvider::new().with_notice(WORDS);
    // At the service itself: the core has not been told.
    provider
        .sign_in(FakeProvider::credentials())
        .await
        .expect("signs in");
    let app = app_with(&provider);
    (app, provider)
}

fn app_with(provider: &FakeProvider) -> App {
    let app = App::new(
        [
            Arc::new(provider.clone()) as Arc<dyn Provider>,
            Arc::new(Second) as Arc<dyn Provider>,
        ],
        Arc::new(NullEngine::new()),
    );
    app.set_delays(Duration::ZERO, Duration::ZERO);
    app
}

fn switch(on: bool) -> Command {
    Command::SetSourceEnabled {
        provider: id("fake"),
        on,
    }
}

fn agree(words: &str) -> Command {
    Command::AgreeToSource {
        provider: id("fake"),
        notice: words.to_owned(),
    }
}

/// What the window was told went wrong, oldest first.
fn errors(events: &mut broadcast::Receiver<Event>) -> Vec<String> {
    let mut errors = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Error(words) = event {
            errors.push(words);
        }
    }
    errors
}

fn is_on(app: &App) -> bool {
    app.sources()[0].on
}

fn is_agreed(app: &App) -> bool {
    let notice = app.sources()[0].notice.clone().expect("has a notice");
    assert_eq!(notice.words, "It is made up.\nNothing comes of it.\n");
    notice.agreed
}

#[tokio::test]
async fn a_source_with_a_notice_is_off_and_asked_nothing_until_it_is_agreed_to() {
    let (app, provider) = with_notice().await;
    // Off, though it is the first and the settings name it.
    assert_eq!(
        listed(&app),
        [("fake".into(), false, false), ("second".into(), true, true)]
    );
    let mut settings = Settings::default();
    settings.sources.enabled = vec!["fake".into(), "second".into()];
    settings.sources.current = "fake".into();
    app.restore(settings);
    assert!(!is_on(&app));
    assert!(!is_agreed(&app));
    assert_eq!(app.source(), Some(id("second")));
    // One with nothing to say has no notice at all.
    assert_eq!(app.sources()[1].notice, None);

    // Nobody asks it who is signed in, though somebody is.
    app.refresh_accounts().await;
    app.refresh_account(&id("fake")).await;
    assert_eq!(app.account(&id("fake")), AuthState::SignedOut);
    assert!(app.sign_in_browsers(&id("fake")).await.is_empty());

    // Nor anything else, whoever asks and whatever for: a song of it may
    // stand in an offline playlist or be asked for by a link.
    let held = |answer: Result<(), CoreError>| {
        assert!(matches!(answer, Err(CoreError::NotAgreed(_))), "{answer:?}");
    };
    held(app.home(&id("fake")).await.map(|_| ()));
    held(
        app.search(&id("fake"), &SearchQuery::new("a"))
            .await
            .map(|_| ()),
    );
    held(app.sign_in_link(&id("fake")).await.map(|_| ()));
    held(
        app.dispatch(Command::SignIn {
            provider: id("fake"),
            credentials: FakeProvider::credentials(),
        })
        .await,
    );
    held(app.dispatch(Command::SignOut(id("fake"))).await);
    held(
        app.dispatch(Command::PlayTracks {
            tracks: provider.tracks().to_vec(),
            start: 0,
        })
        .await,
    );
    assert_eq!(provider.asked(), []);
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));
}

#[tokio::test]
async fn switching_it_on_without_agreeing_is_refused_in_words() {
    let (app, _) = with_notice().await;
    let mut events = app.subscribe();
    app.dispatch(switch(true)).await.unwrap();
    let told = errors(&mut events);
    assert_eq!(told.len(), 1);
    assert!(
        told[0].starts_with("Fake Music stays off until"),
        "{told:?}"
    );
    assert!(!is_on(&app));
    assert!(app.settings().sources.enabled.is_empty());
}

#[tokio::test]
async fn agreeing_switches_it_on_and_asks_who_is_signed_in() {
    let (app, provider) = with_notice().await;
    let mut events = app.subscribe();
    app.dispatch(agree(WORDS)).await.unwrap();
    assert!(is_on(&app));
    assert!(is_agreed(&app));
    assert_eq!(app.settings().sources.enabled, ["fake", "second"]);
    // The answer comes a moment after the switch, with its own event.
    let told = async {
        loop {
            match events.recv().await.expect("the core is there") {
                Event::AccountChanged(_) => break,
                Event::Error(words) => panic!("{words}"),
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), told)
        .await
        .expect("it was asked");
    assert!(matches!(app.account(&id("fake")), AuthState::SignedIn(_)));
    assert!(app.home(&id("fake")).await.is_ok());
    app.dispatch(Command::PlayTracks {
        tracks: provider.tracks().to_vec(),
        start: 0,
    })
    .await
    .unwrap();
    assert!(!provider.asked().is_empty());

    // What is kept is a digest, and nothing of the words.
    let kept = app.settings().to_toml().unwrap();
    assert!(!kept.contains("made up"), "{kept}");
    let digest = &app.settings().sources.agreed["fake"];
    assert!(crate::offline::names::is_stem(digest), "{digest}");

    // Off and on again needs no second agreement.
    app.dispatch(switch(false)).await.unwrap();
    assert!(!is_on(&app));
    assert!(is_agreed(&app));
    app.dispatch(switch(true)).await.unwrap();
    assert!(is_on(&app));
    assert!(errors(&mut events).is_empty());
}

#[tokio::test]
async fn agreeing_to_other_words_changes_nothing() {
    let (app, _) = with_notice().await;
    let mut events = app.subscribe();
    let before = app.settings();
    for other in ["", "It is made up.", WORDS.trim_end()] {
        app.dispatch(agree(other)).await.unwrap();
        assert_eq!(errors(&mut events).len(), 1, "{other:?}");
        assert!(!is_on(&app));
    }
    assert_eq!(app.settings(), before);

    // Nor is there anything to agree to where a source says nothing.
    app.dispatch(Command::AgreeToSource {
        provider: id("second"),
        notice: String::new(),
    })
    .await
    .unwrap();
    assert_eq!(errors(&mut events).len(), 1);
    assert_eq!(app.settings(), before);
    let nobody = Command::AgreeToSource {
        provider: id("nobody"),
        notice: WORDS.to_owned(),
    };
    assert!(matches!(
        app.dispatch(nobody).await,
        Err(CoreError::UnknownProvider(_))
    ));
}

#[tokio::test]
async fn changed_words_are_agreed_to_afresh() {
    let (app, provider) = with_notice().await;
    app.dispatch(agree(WORDS)).await.unwrap();
    provider.set_notice(Some("Now it is riskier.".into()));
    assert!(!is_on(&app));
    assert!(matches!(
        app.home(&id("fake")).await,
        Err(CoreError::NotAgreed(_))
    ));

    // Switching another source leaves it named, waiting for the answer.
    let second = |on| Command::SetSourceEnabled {
        provider: id("second"),
        on,
    };
    app.dispatch(second(true)).await.unwrap();
    assert_eq!(app.settings().sources.enabled, ["fake", "second"]);

    // The old words are no good any more; the new ones are.
    let mut events = app.subscribe();
    app.dispatch(agree(WORDS)).await.unwrap();
    assert_eq!(errors(&mut events).len(), 1);
    assert!(!is_on(&app));
    app.dispatch(agree("Now it is riskier.")).await.unwrap();
    assert!(is_on(&app));
    assert!(errors(&mut events).is_empty());

    // Switched off while it waits, it waits no more.
    provider.set_notice(Some("Riskier still.".into()));
    app.dispatch(switch(false)).await.unwrap();
    assert_eq!(app.settings().sources.enabled, ["second"]);
}

#[tokio::test]
async fn agreeing_to_the_source_the_settings_name_tells_that_it_came_on_show() {
    let (app, _) = with_notice().await;
    let mut settings = Settings::default();
    settings.sources.enabled = vec!["fake".into(), "second".into()];
    settings.sources.current = "fake".into();
    app.restore(settings);
    assert_eq!(app.source(), Some(id("second")));
    let mut events = app.subscribe();
    app.dispatch(agree(WORDS)).await.unwrap();
    assert_eq!(app.source(), Some(id("fake")));
    let mut heard = Vec::new();
    while let Ok(event) = events.try_recv() {
        heard.push(event);
    }
    assert!(heard.contains(&Event::SourceChanged), "{heard:?}");
}

#[tokio::test]
async fn what_was_agreed_to_is_kept_across_a_restart() {
    let (app, provider) = with_notice().await;
    app.dispatch(agree(WORDS)).await.unwrap();
    let written = app.settings().to_toml().unwrap();

    let again = app_with(&provider);
    again.restore(Settings::from_toml(&written).unwrap());
    assert!(is_on(&again));
    assert!(is_agreed(&again));
    again.refresh_accounts().await;
    assert!(matches!(again.account(&id("fake")), AuthState::SignedIn(_)));

    // An import from the old app has no word for it and leaves it.
    again
        .dispatch(Command::ImportSettings(Box::default()))
        .await
        .unwrap();
    assert!(is_on(&again));

    // With other words by then it starts switched off.
    provider.set_notice(Some("Now it is riskier.".into()));
    let later = app_with(&provider);
    later.restore(Settings::from_toml(&written).unwrap());
    assert!(!is_on(&later));
}

#[tokio::test]
async fn with_nothing_else_there_no_source_is_on() {
    let provider = FakeProvider::new().with_notice(WORDS);
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );
    assert_eq!(app.source(), None);
    app.dispatch(agree(WORDS)).await.unwrap();
    assert_eq!(app.source(), Some(id("fake")));
}

#[tokio::test]
async fn an_add_on_is_listed_until_a_source_has_its_id() {
    let app = two_sources();
    let add_ons = app.add_ons();
    assert_eq!(add_ons.len(), 1);
    assert_eq!(add_ons[0].id, "tidal");
    assert_eq!(
        add_ons[0].page,
        "https://github.com/Azalea224/azmusic-tidal"
    );

    let installed = App::new(
        [
            Arc::new(FakeProvider::new()) as Arc<dyn Provider>,
            Arc::new(Named(id("tidal"))) as Arc<dyn Provider>,
        ],
        Arc::new(NullEngine::new()),
    );
    // Installed is enough: it need not be on.
    assert!(!installed.sources()[1].on);
    assert_eq!(installed.add_ons(), []);
}

/// A source that is nothing but its id.
struct Named(ProviderId);

#[async_trait::async_trait]
impl Provider for Named {
    fn id(&self) -> &ProviderId {
        &self.0
    }

    fn display_name(&self) -> &str {
        "Named"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none()
    }

    async fn playback(
        &self,
        _track: &TrackId,
        _options: &ResolveOptions,
    ) -> Result<Playback, ProviderError> {
        Err(ProviderError::Unplayable("nothing plays here".into()))
    }
}
