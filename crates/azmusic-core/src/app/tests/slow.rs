// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of a source that takes its time to answer who is signed in and
//! what it needs: it holds up nobody else, and an answer that comes too
//! late changes nothing.

use tokio::sync::Semaphore;

use super::*;

/// A source with accounts that works out its answers when it is asked and
/// gives each only once it is let. Copies are the same source.
#[derive(Clone)]
struct Slow {
    id: ProviderId,
    /// The service behind it.
    inner: FakeProvider,
    accounts: Question,
    needs: Question,
}

#[derive(Clone)]
struct Question {
    /// How often it was asked.
    asked: Arc<Mutex<usize>>,
    /// One answer is given for each permit, in the order asked.
    gate: Arc<Semaphore>,
}

impl Question {
    fn new() -> Self {
        Self {
            asked: Arc::default(),
            gate: Arc::new(Semaphore::new(0)),
        }
    }

    async fn wait(&self) {
        *self.asked.lock().unwrap() += 1;
        self.gate.acquire().await.unwrap().forget();
    }

    fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
    }

    fn let_go(&self) {
        self.gate.add_permits(1);
    }
}

impl Slow {
    fn new() -> Self {
        Self {
            id: id("slow"),
            inner: FakeProvider::new(),
            accounts: Question::new(),
            needs: Question::new(),
        }
    }

    /// The same with somebody signed in at the service.
    async fn signed_in() -> Self {
        let slow = Self::new();
        slow.inner
            .sign_in(FakeProvider::credentials())
            .await
            .unwrap();
        slow
    }
}

fn slow_program() -> Requirement {
    Requirement {
        name: "slow-program".into(),
        ..missing_program()
    }
}

#[async_trait::async_trait]
impl Provider for Slow {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Slow Music"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none().with(Capability::Auth)
    }

    fn notice(&self) -> Option<String> {
        self.inner.notice()
    }

    async fn auth_state(&self) -> AuthState {
        let answer = self.inner.auth_state().await;
        self.accounts.wait().await;
        answer
    }

    async fn sign_in(&self, credentials: Credentials) -> azmusic_provider::Result<Account> {
        self.inner.sign_in(credentials).await
    }

    async fn sign_out(&self) -> azmusic_provider::Result<()> {
        self.inner.sign_out().await
    }

    async fn requirements(&self) -> Vec<Requirement> {
        self.needs.wait().await;
        vec![slow_program()]
    }

    async fn playback(
        &self,
        _track: &TrackId,
        _options: &ResolveOptions,
    ) -> Result<Playback, ProviderError> {
        Err(ProviderError::Unplayable("nothing plays here".into()))
    }
}

/// The slow source, listed first, beside the made-up service with
/// somebody signed in and [`Second`], which needs a program; the sources
/// named are on.
async fn app_with(slow: &Slow, on: &[&str]) -> App {
    let quick = FakeProvider::new();
    quick.sign_in(FakeProvider::credentials()).await.unwrap();
    let app = App::new(
        [
            Arc::new(slow.clone()) as Arc<dyn Provider>,
            Arc::new(quick) as Arc<dyn Provider>,
            Arc::new(Second) as Arc<dyn Provider>,
        ],
        Arc::new(NullEngine::new()),
    );
    let mut settings = Settings::default();
    settings.sources.enabled = on.iter().map(|&name| name.to_owned()).collect();
    app.restore(settings);
    app
}

fn switch(on: bool) -> Command {
    Command::SetSourceEnabled {
        provider: id("slow"),
        on,
    }
}

/// Dispatches a command that must not wait for the slow source.
async fn at_once(app: &App, command: Command) {
    tokio::time::timeout(Duration::from_secs(5), app.dispatch(command))
        .await
        .expect("the command does not wait")
        .expect("the command succeeds");
}

/// Lets everything run that can.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

fn is_signed_in(app: &App, name: &str) -> bool {
    matches!(app.account(&id(name)), AuthState::SignedIn(_))
}

fn needed(app: &App) -> Option<Vec<String>> {
    let needs = app.requirements()?;
    Some(needs.into_iter().map(|need| need.name).collect())
}

/// How often this was told.
fn told(events: &mut broadcast::Receiver<Event>, what: &Event) -> usize {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| event == what)
        .count()
}

#[tokio::test]
async fn a_slow_source_does_not_hold_what_another_needs() {
    let slow = Slow::new();
    let app = app_with(&slow, &["slow", "fake", "second"]).await;
    let mut events = app.subscribe();
    let look = tokio::spawn({
        let app = app.clone();
        async move { app.check_requirements().await }
    });
    settle().await;
    assert_eq!(needed(&app).unwrap(), ["second-program"]);
    assert_eq!(told(&mut events, &Event::RequirementsChanged), 1);
    // The look is done when all have answered.
    assert!(!look.is_finished());

    slow.needs.let_go();
    look.await.unwrap();
    // In the order the sources are listed in, not the one they answered.
    assert_eq!(needed(&app).unwrap(), ["slow-program", "second-program"]);
    assert_eq!(told(&mut events, &Event::RequirementsChanged), 1);

    // While it is asked again, what it said last stands.
    let look = tokio::spawn({
        let app = app.clone();
        async move { app.check_requirements().await }
    });
    settle().await;
    assert_eq!(needed(&app).unwrap(), ["slow-program", "second-program"]);
    slow.needs.let_go();
    look.await.unwrap();
    assert_eq!(told(&mut events, &Event::RequirementsChanged), 0);
}

#[tokio::test]
async fn that_nothing_is_needed_is_said_once_everyone_has_answered() {
    let slow = Slow::new();
    let app = app_with(&slow, &["slow", "fake"]).await;
    let look = tokio::spawn({
        let app = app.clone();
        async move { app.check_requirements().await }
    });
    settle().await;
    // The made-up service needs nothing; the slow one is still to say.
    assert_eq!(app.requirements(), None);
    slow.needs.let_go();
    look.await.unwrap();
    assert_eq!(needed(&app).unwrap(), ["slow-program"]);
}

#[tokio::test]
async fn a_slow_source_does_not_hold_who_is_signed_in_to_another() {
    let slow = Slow::signed_in().await;
    let app = app_with(&slow, &["slow", "fake"]).await;
    let asked = tokio::spawn({
        let app = app.clone();
        async move { app.refresh_accounts().await }
    });
    settle().await;
    assert!(is_signed_in(&app, "fake"));
    assert!(!is_signed_in(&app, "slow"));
    slow.accounts.let_go();
    asked.await.unwrap();
    assert!(is_signed_in(&app, "slow"));
}

#[tokio::test]
async fn a_source_is_switched_on_before_it_has_answered() {
    let slow = Slow::signed_in().await;
    let app = app_with(&slow, &["fake"]).await;
    let mut events = app.subscribe();
    at_once(&app, switch(true)).await;
    assert!(app.sources()[0].on);
    assert!(!is_signed_in(&app, "slow"));

    settle().await;
    slow.accounts.let_go();
    slow.needs.let_go();
    settle().await;
    assert!(is_signed_in(&app, "slow"));
    assert_eq!(needed(&app).unwrap(), ["slow-program"]);
    let account = Event::AccountChanged(id("slow"));
    assert_eq!(told(&mut events, &account), 1);

    // Off again, what it needs is forgotten at once.
    at_once(&app, switch(false)).await;
    assert_eq!(needed(&app).unwrap(), [""; 0]);
}

#[tokio::test]
async fn agreeing_to_a_source_does_not_wait_for_it_either() {
    let slow = Slow::signed_in().await;
    slow.inner.set_notice(Some("It is slow.".into()));
    let app = app_with(&slow, &["fake"]).await;
    let agree = Command::AgreeToSource {
        provider: id("slow"),
        notice: "It is slow.".into(),
    };
    at_once(&app, agree).await;
    assert!(app.sources()[0].on);
    settle().await;

    // Its words change while it answers: it is off, and not believed.
    slow.inner.set_notice(Some("It is slower.".into()));
    slow.accounts.let_go();
    slow.needs.let_go();
    settle().await;
    assert!(!is_signed_in(&app, "slow"));
    assert!(!needed(&app).unwrap().contains(&"slow-program".to_owned()));
}

#[tokio::test]
async fn an_answer_that_comes_after_the_source_was_switched_off_changes_nothing() {
    let slow = Slow::signed_in().await;
    let app = app_with(&slow, &["fake"]).await;
    at_once(&app, switch(true)).await;
    settle().await;
    assert_eq!((slow.accounts.asked(), slow.needs.asked()), (1, 1));
    at_once(&app, switch(false)).await;
    settle().await;

    let mut events = app.subscribe();
    slow.accounts.let_go();
    slow.needs.let_go();
    settle().await;
    assert!(!is_signed_in(&app, "slow"));
    assert_eq!(needed(&app).unwrap(), [""; 0]);
    assert!(events.try_recv().is_err());
    // Nor was it asked anything more.
    assert_eq!((slow.accounts.asked(), slow.needs.asked()), (1, 1));
}

#[tokio::test]
async fn an_answer_from_before_the_source_was_off_and_on_again_is_dropped() {
    let slow = Slow::signed_in().await;
    let app = app_with(&slow, &["fake"]).await;
    at_once(&app, switch(true)).await;
    settle().await;
    at_once(&app, switch(false)).await;
    // Signed out at the service meanwhile.
    slow.inner.sign_out().await.unwrap();
    at_once(&app, switch(true)).await;
    settle().await;
    assert_eq!(slow.accounts.asked(), 2);
    let mut events = app.subscribe();
    slow.accounts.let_go();
    settle().await;
    slow.accounts.let_go();
    settle().await;
    assert!(!is_signed_in(&app, "slow"));
    let account = Event::AccountChanged(id("slow"));
    assert_eq!(told(&mut events, &account), 0);
}

#[tokio::test]
async fn a_sign_in_meanwhile_is_not_undone_by_an_older_answer() {
    let slow = Slow::new();
    let app = app_with(&slow, &["slow"]).await;
    let sign_in = || Command::SignIn {
        provider: id("slow"),
        credentials: FakeProvider::credentials(),
    };
    let asked = tokio::spawn({
        let app = app.clone();
        async move { app.refresh_accounts().await }
    });
    settle().await;
    at_once(&app, sign_in()).await;
    slow.accounts.let_go();
    asked.await.unwrap();
    assert!(is_signed_in(&app, "slow"));

    // The same for what is asked after a sign-out.
    let sign_out = tokio::spawn({
        let app = app.clone();
        async move { app.dispatch(Command::SignOut(id("slow"))).await }
    });
    settle().await;
    at_once(&app, sign_in()).await;
    slow.accounts.let_go();
    sign_out.await.unwrap().unwrap();
    assert!(is_signed_in(&app, "slow"));
}

#[tokio::test]
async fn a_notice_is_digested_again_only_when_its_words_change() {
    let slow = Slow::new();
    slow.inner.set_notice(Some("It is slow.".into()));
    let app = app_with(&slow, &["slow", "fake"]).await;
    let look = || {
        let _ = (app.sources(), app.source(), app.provider(&id("slow")));
        app.notices().made
    };
    // Nothing was agreed to, so there is nothing to compare with.
    assert_eq!(look(), 0);
    let agree = |words: &str| Command::AgreeToSource {
        provider: id("slow"),
        notice: words.to_owned(),
    };
    at_once(&app, agree("It is slow.")).await;
    assert!(app.sources()[0].on);
    for _ in 0..3 {
        assert_eq!(look(), 1);
    }

    slow.inner.set_notice(Some("It is slower.".into()));
    assert!(!app.sources()[0].on);
    for _ in 0..3 {
        assert_eq!(look(), 2);
    }
    at_once(&app, agree("It is slower.")).await;
    assert!(app.sources()[0].on);
    assert_eq!(look(), 2);
}
