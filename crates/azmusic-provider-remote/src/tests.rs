// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two ends joined with no program between them.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{Page, ProviderId, Track, TrackId};
use azmusic_provider::testkit::{
    FakePlayer, FakeProvider, check_account, check_conformance, check_requirements,
};
use azmusic_provider::{
    Account, AuthState, Capabilities, Capability, Credentials, LinkSignIn, LinkTarget,
    MemorySecrets, Playback, Provider, ProviderError, RequirementState, ResolveOptions, Result,
    SaveTarget, SavedFile, SecretError, SecretStore, SignInMethod,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::host::{Reader, Writer};
use crate::scratch::Scratch;
use crate::wire::{Description, LINE_LIMIT, LinkKind, LinkPattern};
use crate::{About, Link, Manifest, RemoteProvider};

mod account;
mod believed;
mod flood;
mod forgotten;
mod off;
mod picked;
mod taken;
mod waits;

/// What an add-on's file says of the made-up service: less than the
/// service is, so that it shows which of the two is being believed.
fn manifest() -> Manifest {
    Manifest {
        id: ProviderId::new("fake").unwrap(),
        name: "Fake Music".into(),
        version: "0.1.0".into(),
        protocol: 1,
        program: PathBuf::from("/nowhere/fake-music"),
        notice: Some("Fake Music is not a real service.".into()),
        description: Description {
            capabilities: Capabilities::none()
                .with(Capability::Search)
                .with(Capability::Auth),
            sign_in_methods: vec![SignInMethod::Link],
            ..Description::default()
        },
        folder: PathBuf::from("/nowhere"),
    }
}

/// What the made-up service's addresses look like.
fn about() -> About {
    let page = |path: &str, kind| LinkPattern {
        host: "fake.example".into(),
        path: path.into(),
        kind,
    };
    About {
        track_url: Some("https://fake.example/track/{id}".into()),
        links: vec![
            page("/track/", LinkKind::Track),
            page("/album/", LinkKind::Album),
            page("/artist/", LinkKind::Artist),
            page("/playlist/", LinkKind::Playlist),
        ],
    }
}

fn known_track() -> TrackId {
    FakeProvider::new().tracks()[0].id.clone()
}

type Ends = (ReadHalf<DuplexStream>, WriteHalf<DuplexStream>);

/// The two ends of a link in memory: azmusic's and the add-on's.
fn ends() -> (Ends, Ends) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    (tokio::io::split(ours), tokio::io::split(theirs))
}

/// A provider served at one end of a link and azmusic's end of it.
struct Joined {
    remote: RemoteProvider,
    /// The add-on's end, serving.
    serving: JoinHandle<std::io::Result<()>>,
    /// Where azmusic keeps the add-on's secret.
    secrets: Arc<MemorySecrets>,
}

fn join(provider: impl Provider + 'static) -> Joined {
    join_made(|_| Arc::new(provider))
}

/// The made-up service as an add-on has to be: with a stream at an
/// address azmusic takes from one.
fn made_up() -> FakeProvider {
    FakeProvider::new().with_stream_url("https://fake.example/audio.flac")
}

/// Joins a provider that is made with the link's secret store.
fn join_made(make: impl FnOnce(Arc<dyn SecretStore>) -> Arc<dyn Provider>) -> Joined {
    let ((our_reader, our_writer), (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    let provider = make(link.secrets());
    let serving = tokio::spawn(link.serve(provider, about()));
    let secrets = Arc::new(MemorySecrets::new());
    let remote = RemoteProvider::over(manifest(), secrets.clone(), our_reader, our_writer);
    Joined {
        remote,
        serving,
        secrets,
    }
}

/// Waits, for a few seconds at most, until `is_so`.
async fn until(what: &str, is_so: impl Fn() -> bool) {
    for _ in 0..500 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited five seconds for {what}");
}

fn words(error: &ProviderError) -> String {
    error.to_string()
}

#[tokio::test]
async fn the_made_up_service_conforms_through_the_link() {
    let joined = join(made_up());
    // Its file says less than it is, and the rules are for what it is:
    // that is known once its program has said it, which it does before
    // it answers the first thing asked.
    assert_eq!(joined.remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(
        joined.remote.capabilities(),
        FakeProvider::new().capabilities()
    );
    check_conformance(&joined.remote, &known_track()).await;
    check_account(&joined.remote, FakeProvider::credentials(), &known_track()).await;
}

#[tokio::test]
async fn it_conforms_from_several_threads_at_once() {
    // Calls side by side, each answered under its own number.
    let joined = Arc::new(join(FakeProvider::new()));
    let mut asking = Vec::new();
    for _ in 0..8 {
        let joined = joined.clone();
        asking.push(tokio::spawn(async move {
            let track = joined.remote.track(&known_track()).await.unwrap();
            assert_eq!(track.id, known_track());
            let found = joined
                .remote
                .search(&azmusic_model::SearchQuery::new(track.title.clone()))
                .await
                .unwrap();
            assert!(!found.shelves.is_empty());
        }));
    }
    for asked in asking {
        asked.await.unwrap();
    }
}

#[tokio::test]
async fn what_the_source_is_comes_from_its_file_until_its_program_says() {
    let joined = join(FakeProvider::new());
    let remote = &joined.remote;
    let track = known_track();

    // Always the file's.
    assert_eq!(remote.id().as_str(), "fake");
    assert_eq!(remote.display_name(), "Fake Music");
    assert_eq!(
        remote.notice().as_deref(),
        Some("Fake Music is not a real service.")
    );
    assert!(!remote.plays_folders());
    assert_eq!(remote.application(), None);

    // The file's, for now.
    assert_eq!(
        remote.capabilities(),
        Capabilities::none()
            .with(Capability::Search)
            .with(Capability::Auth)
    );
    assert_eq!(remote.sign_in_methods(), [SignInMethod::Link]);
    assert_eq!(remote.track_url(&track), None);
    assert_eq!(remote.link_target("https://fake.example/track/t1"), None);
    assert_eq!(remote.process_id(), None);

    // The first thing asked starts the program, which says what it is
    // before it answers.
    remote.track(&track).await.expect("the track is known");
    assert_eq!(remote.capabilities(), FakeProvider::new().capabilities());
    // A browser's sign-in cannot be offered over the link.
    assert_eq!(remote.sign_in_methods(), [SignInMethod::Cookies]);
    assert_eq!(remote.save_notice(), None);
    assert_eq!(
        remote.track_url(&track),
        Some(format!("https://fake.example/track/{}", track.raw()))
    );
    let foreign: TrackId = "someone-else:1".parse().unwrap();
    assert_eq!(remote.track_url(&foreign), None);
    assert_eq!(
        remote.link_target("https://fake.example/track/t1?si=tracker"),
        Some(LinkTarget::Track("fake:t1".parse().unwrap()))
    );
    assert_eq!(
        remote.link_target("https://fake.example/playlist/p1"),
        Some(LinkTarget::Playlist("fake:p1".parse().unwrap()))
    );
    assert_eq!(remote.link_target("https://other.example/track/t1"), None);
    // The file's still.
    assert_eq!(remote.display_name(), "Fake Music");
    assert_eq!(
        remote.notice().as_deref(),
        Some("Fake Music is not a real service.")
    );
    // No program of this end's making is at the other end.
    assert_eq!(remote.process_id(), None);
}

#[tokio::test]
async fn a_notice_about_saving_is_passed_on() {
    let joined = join(FakeProvider::new().with_save_notice("Saving asks as you."));
    assert_eq!(joined.remote.save_notice(), None);
    assert_eq!(joined.remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(
        joined.remote.save_notice().as_deref(),
        Some("Saving asks as you.")
    );
}

#[tokio::test]
async fn a_player_of_the_add_ons_own_does_not_cross_the_link() {
    let provider = FakeProvider::new().with_player(FakePlayer::new());
    assert!(provider.capabilities().has(Capability::OwnPlayer));
    let joined = join(provider);
    let error = joined
        .remote
        .playback(&known_track(), &ResolveOptions::default())
        .await
        .expect_err("a player cannot be handed over");
    assert!(words(&error).contains("player of its own"), "{error}");
    assert!(!joined.remote.capabilities().has(Capability::OwnPlayer));
    assert!(joined.remote.capabilities().has(Capability::Search));
}

#[tokio::test]
async fn a_stream_comes_back_as_the_provider_gave_it() {
    let joined = join(FakeProvider::new().with_stream_url("https://cdn.example/a?token=t"));
    let playback = joined
        .remote
        .playback(&known_track(), &ResolveOptions::default())
        .await
        .unwrap();
    let Playback::Stream(stream) = playback else {
        panic!("a stream was expected");
    };
    assert_eq!(stream.url, "https://cdn.example/a?token=t");
}

#[tokio::test]
async fn a_pasted_address_sign_in_is_begun_and_finished_over_the_link() {
    let joined = join(FakeProvider::new().with_pasted_link());
    let remote = &joined.remote;
    assert_eq!(
        remote.sign_in_page().await.as_deref(),
        Ok(FakeProvider::SIGN_IN_PAGE)
    );
    assert_eq!(remote.sign_in_methods(), [SignInMethod::PastedLink]);
    assert!(remote.sign_in_link().await.is_err());
    let address = Credentials::Address(FakeProvider::SIGNED_IN_ADDRESS.to_owned());
    let account = remote.sign_in(address).await.expect("it signs in");
    assert_eq!(account.name, FakeProvider::LISTENER);
    assert!(matches!(remote.auth_state().await, AuthState::SignedIn(_)));

    // A source without such a sign-in says so in its own words.
    let ordinary = join(FakeProvider::new());
    assert_eq!(
        ordinary.remote.sign_in_page().await,
        Err(ProviderError::Unsupported(Capability::Auth))
    );
}

#[tokio::test]
async fn a_track_is_saved_where_azmusic_said() {
    let scratch = Scratch::new();
    let joined = join(FakeProvider::new());
    let track: Track = joined.remote.track(&known_track()).await.unwrap();
    let target = SaveTarget::new(scratch.path(), "abc123").unwrap();
    let saved: SavedFile = joined
        .remote
        .save(&track, &target, &ResolveOptions::default())
        .await
        .expect("it saves");
    assert!(target.holds(&saved.audio), "{saved:?}");
    assert!(saved.audio.is_file());
    let cover = saved.cover.expect("the made-up service has a cover");
    assert!(target.holds(&cover) && cover.is_file());
}

/// A provider whose home page never comes, and which says when it was
/// asked and when the wait was given up.
#[derive(Clone, Default)]
struct Stuck {
    asked: Arc<Notify>,
    given_up: Arc<AtomicBool>,
}

struct SaysWhenDropped(Arc<AtomicBool>);

impl Drop for SaysWhenDropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Provider for Stuck {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("fake").unwrap())
    }

    fn display_name(&self) -> &str {
        "Stuck"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none().with(Capability::Home)
    }

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn home(&self) -> Result<Page> {
        let _waiting = SaysWhenDropped(self.given_up.clone());
        self.asked.notify_one();
        std::future::pending().await
    }

    async fn explore(&self) -> Result<Page> {
        panic!("the explore page gives way");
    }

    async fn save(&self, _: &Track, _: &SaveTarget, _: &ResolveOptions) -> Result<SavedFile> {
        std::future::pending().await
    }

    async fn sign_in_link(&self) -> Result<LinkSignIn> {
        Ok(LinkSignIn {
            url: "https://stuck.example/link".into(),
            code: Some("ABCD".into()),
            expires_in: Duration::from_secs(600),
        })
    }

    async fn sign_in(&self, _: Credentials) -> Result<Account> {
        std::future::pending().await
    }

    async fn sign_out(&self) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_call_given_up_is_dropped_at_the_add_ons_end() {
    let stuck = Stuck::default();
    let joined = join(stuck.clone());
    tokio::select! {
        _ = joined.remote.home() => panic!("the home page never comes"),
        () = stuck.asked.notified() => {}
    }
    // The wait was dropped there, which told the add-on.
    until("the add-on to drop the call", || {
        stuck.given_up.load(Ordering::SeqCst)
    })
    .await;
    // And the link is as good as before.
    assert_eq!(joined.remote.sign_out().await, Ok(()));
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_ends_in_the_middle_of_a_call_fails_it_in_words() {
    let stuck = Stuck::default();
    let joined = Arc::new(join(stuck.clone()));
    let asking = {
        let joined = joined.clone();
        tokio::spawn(async move { joined.remote.home().await })
    };
    stuck.asked.notified().await;
    joined.serving.abort();

    let error = asking.await.unwrap().expect_err("nobody is left to answer");
    assert_eq!(
        error,
        ProviderError::Other("The Fake Music add-on stopped before it answered.".into())
    );
    // Not started again straight away.
    let error = joined.remote.explore().await.unwrap_err();
    assert_eq!(
        error,
        ProviderError::Other(
            "The Fake Music add-on stopped. azmusic starts it again in a few seconds.".into()
        )
    );
    // What needs no answer in words has one all the same. Who is
    // signed in was never heard, so the add-on is asked once more when
    // it may be started again; there, it cannot be.
    assert_eq!(joined.remote.requirements().await, []);
    assert_eq!(joined.remote.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn a_provider_that_gives_way_answers_that_it_did() {
    let joined = join(Stuck::default());
    let error = joined.remote.explore().await.unwrap_err();
    assert_eq!(
        error,
        ProviderError::Other("the add-on failed while it worked on this".into())
    );
    assert_eq!(joined.remote.sign_out().await, Ok(()));
}

#[tokio::test(start_paused = true)]
async fn a_call_is_given_up_on_after_two_minutes_and_a_save_is_not() {
    let stuck = Stuck::default();
    // A program that is stuck is ended, so there has to be a way to
    // start it again.
    let Restarted {
        remote,
        starts,
        serving,
    } = {
        let stuck = stuck.clone();
        restarted_with(move || Arc::new(stuck.clone()))
    };
    let remote = &remote;

    // The program said what it is after the call was asked, so it is
    // late with the home page and not stuck: the call is given up, the
    // add-on is told, and nothing is ended.
    let began = tokio::time::Instant::now();
    let error = remote.home().await.unwrap_err();
    assert_eq!(
        error,
        ProviderError::Other("The Fake Music add-on did not answer in time.".into())
    );
    assert_eq!(began.elapsed(), Duration::from_secs(120));
    until("the add-on to drop the call", || {
        stuck.given_up.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert!(!serving.lock().unwrap()[0].is_finished());

    // A save is whoever asked's to give up on.
    let track = FakeProvider::new().tracks()[0].clone();
    let target = SaveTarget::new("/nowhere", "abc").unwrap();
    let options = ResolveOptions::default();
    let save = remote.save(&track, &target, &options);
    let an_hour = Duration::from_secs(3600);
    assert!(tokio::time::timeout(an_hour, save).await.is_err());

    // A sign-in the user finishes in a browser is waited for as long as
    // the add-on said the link lasts. The program says nothing in all
    // that time, as it should: the user not finishing ends nothing.
    let link = remote.sign_in_link().await.unwrap();
    assert_eq!(link.expires_in, Duration::from_secs(600));
    let began = tokio::time::Instant::now();
    let error = remote.sign_in(Credentials::Link).await.unwrap_err();
    assert!(words(&error).contains("did not answer in time"), "{error}");
    assert_eq!(began.elapsed(), Duration::from_secs(600));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert!(!serving.lock().unwrap()[0].is_finished());
    // Any other sign-in for two minutes, and this program says nothing
    // in them, which is what a stuck one does: it is ended.
    let began = tokio::time::Instant::now();
    let token = Credentials::Token("t".into());
    assert!(remote.sign_in(token).await.is_err());
    assert_eq!(began.elapsed(), Duration::from_secs(120));
    let first = serving.lock().unwrap().remove(0);
    assert!(matches!(first.await, Ok(Ok(()))));
}

/// A source whose add-on is "started" in memory, as often as asked: how
/// many times, and the add-ons' ends.
struct Restarted {
    remote: RemoteProvider,
    starts: Arc<AtomicUsize>,
    serving: Arc<Mutex<Vec<JoinHandle<std::io::Result<()>>>>>,
}

fn restarted() -> Restarted {
    restarted_with(|| Arc::new(FakeProvider::new()))
}

/// The same, with the provider each "program" serves made by `make`.
fn restarted_with(make: impl Fn() -> Arc<dyn Provider> + Send + Sync + 'static) -> Restarted {
    let starts = Arc::new(AtomicUsize::new(0));
    let serving = Arc::new(Mutex::new(Vec::new()));
    let start = {
        let (starts, serving) = (starts.clone(), serving.clone());
        move || {
            starts.fetch_add(1, Ordering::SeqCst);
            let ((our_reader, our_writer), (their_reader, their_writer)) = ends();
            let link = Link::new(their_reader, their_writer);
            let add_on = tokio::spawn(link.serve(make(), about()));
            serving.lock().unwrap().push(add_on);
            Ok((
                Box::new(our_reader) as Reader,
                Box::new(our_writer) as Writer,
            ))
        }
    };
    Restarted {
        remote: RemoteProvider::started_by(manifest(), Arc::new(MemorySecrets::new()), start),
        starts,
        serving,
    }
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_ended_is_started_again_but_not_at_once() {
    let Restarted {
        remote,
        starts,
        serving,
    } = restarted();
    let track = known_track();
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    remote.track(&track).await.unwrap();
    remote.track(&track).await.unwrap();
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    // The add-on ends by itself.
    serving.lock().unwrap()[0].abort();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let resting = "The Fake Music add-on stopped. azmusic starts it again in a few seconds.";
    for _ in 0..3 {
        let error = remote.track(&track).await.unwrap_err();
        assert_eq!(error, ProviderError::Other(resting.into()));
    }
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(remote.track(&track).await.is_err());
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    // Ten seconds after it was started.
    tokio::time::sleep(Duration::from_secs(2)).await;
    remote.track(&track).await.expect("it was started again");
    assert_eq!(starts.load(Ordering::SeqCst), 2);

    // And not again for another ten.
    serving.lock().unwrap()[1].abort();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(remote.track(&track).await.is_err());
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    tokio::time::sleep(Duration::from_secs(10)).await;
    remote.track(&track).await.expect("it was started again");
    assert_eq!(starts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn shutting_down_closes_the_link_and_the_next_call_opens_one() {
    let Restarted {
        remote,
        starts,
        serving,
    } = restarted();
    let track = known_track();
    // Nothing to shut down yet, which is no trouble.
    remote.shut_down().await;
    remote.track(&track).await.unwrap();

    remote.shut_down().await;
    // The add-on saw its input close, and ended as an add-on does.
    let first = serving.lock().unwrap().remove(0);
    assert!(matches!(first.await, Ok(Ok(()))));
    // It was told to stop: there is no waiting to start it again.
    remote.track(&track).await.expect("it was started again");
    assert_eq!(starts.load(Ordering::SeqCst), 2);

    // Dropping does the same without being asked.
    drop(remote);
    let second = serving.lock().unwrap().remove(0);
    assert!(matches!(second.await, Ok(Ok(()))));
}

#[tokio::test(start_paused = true)]
async fn an_add_on_that_cannot_be_started_is_what_is_missing() {
    let start = || Err(std::io::ErrorKind::NotFound.into());
    let remote = RemoteProvider::started_by(manifest(), Arc::new(MemorySecrets::new()), start);
    let requirements = remote.requirements().await;
    check_requirements(&requirements);
    assert_eq!(requirements.len(), 1);
    assert_eq!(requirements[0].state, RequirementState::Broken);
    assert_eq!(requirements[0].name, "Fake Music add-on");

    // Asked again within the ten seconds it is not tried again, and
    // the error says as much as is known.
    let error = remote.home().await.unwrap_err();
    assert!(words(&error).contains("Fake Music add-on"), "{error}");
    // Who is signed in was never heard: nobody, once the add-on could
    // be tried again and could not be started then either.
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
}

/// A provider that keeps its sign-in where it is told to, as a real one
/// does: a token, under a key of its own choosing.
struct Keeper {
    secrets: Arc<dyn SecretStore>,
}

fn kept(error: SecretError) -> ProviderError {
    ProviderError::Other(error.0)
}

#[async_trait]
impl Provider for Keeper {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("fake").unwrap())
    }

    fn display_name(&self) -> &str {
        "Keeper"
    }

    /// More once somebody is signed in, as a real service has.
    fn capabilities(&self) -> Capabilities {
        Capabilities::none().with(Capability::Auth)
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Cookies]
    }

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn auth_state(&self) -> AuthState {
        match self.secrets.load("a-key-of-its-own").await {
            Ok(Some(token)) => AuthState::SignedIn(Account {
                name: format!("holder of {} bytes", token.len()),
                avatar_url: None,
                premium: None,
            }),
            _ => AuthState::SignedOut,
        }
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let Credentials::Token(token) = credentials else {
            return Err(ProviderError::Other("Keeper takes a token".into()));
        };
        self.secrets
            .save("a-key-of-its-own", &token)
            .await
            .map_err(kept)?;
        Ok(Account {
            name: "Keeper".into(),
            avatar_url: None,
            premium: None,
        })
    }

    async fn sign_out(&self) -> Result<()> {
        self.secrets.clear("another-key").await.map_err(kept)
    }
}

#[tokio::test]
async fn the_add_on_keeps_its_sign_in_in_azmusics_store() {
    let joined = join_made(|secrets| Arc::new(Keeper { secrets }));
    let remote = &joined.remote;
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    assert_eq!(joined.secrets.load("fake").await, Ok(None));

    let token = Credentials::Token("a \"token\"\nof two lines".into());
    remote.sign_in(token).await.expect("it signs in");
    // Under the source's id, whatever the add-on called it.
    assert_eq!(
        joined.secrets.load("fake").await,
        Ok(Some("a \"token\"\nof two lines".into()))
    );
    assert_eq!(joined.secrets.load("a-key-of-its-own").await, Ok(None));
    let AuthState::SignedIn(account) = remote.auth_state().await else {
        panic!("somebody is signed in");
    };
    assert_eq!(account.name, "holder of 22 bytes");

    remote.sign_out().await.expect("it signs out");
    assert_eq!(joined.secrets.load("fake").await, Ok(None));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
}

/// A store that keeps nothing and says why.
struct Locked;

#[async_trait]
impl SecretStore for Locked {
    fn place(&self) -> String {
        "nowhere".into()
    }

    async fn load(&self, _: &str) -> Result<Option<String>, SecretError> {
        Err(SecretError("The keyring is locked.".into()))
    }

    async fn save(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError("The keyring is locked.".into()))
    }

    async fn clear(&self, _: &str) -> Result<(), SecretError> {
        Err(SecretError("The keyring is locked.".into()))
    }
}

#[tokio::test]
async fn a_store_that_cannot_keep_says_so_to_the_add_on() {
    let ((our_reader, our_writer), (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    let keeper = Keeper {
        secrets: link.secrets(),
    };
    let _serving = tokio::spawn(link.serve(Arc::new(keeper), about()));
    let remote = RemoteProvider::over(manifest(), Arc::new(Locked), our_reader, our_writer);
    let error = remote
        .sign_in(Credentials::Token("hunter2".into()))
        .await
        .unwrap_err();
    assert_eq!(error, ProviderError::Other("The keyring is locked.".into()));
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn a_secret_asked_for_early_is_answered_once_the_add_on_serves() {
    let ((our_reader, our_writer), (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    let secrets = link.secrets();
    assert!(!secrets.place().is_empty());
    let early = {
        let secrets = secrets.clone();
        tokio::spawn(async move { secrets.load("anything").await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!early.is_finished());

    let serving = tokio::spawn(link.serve(Arc::new(FakeProvider::new()), about()));
    let kept = Arc::new(MemorySecrets::new());
    kept.save("fake", "from before").await.unwrap();
    let remote = RemoteProvider::over(manifest(), kept, our_reader, our_writer);
    // Something has to be asked for there to be a link at all.
    remote.track(&known_track()).await.unwrap();
    assert_eq!(early.await.unwrap(), Ok(Some("from before".into())));

    // With the link gone there is nobody to ask, and that is said.
    drop(remote);
    assert!(matches!(serving.await, Ok(Ok(()))));
    let error = secrets.load("anything").await.unwrap_err();
    assert!(error.0.contains("no longer there"), "{error}");
}

/// A provider that is more once somebody is signed in.
#[derive(Default)]
struct Growing {
    signed_in: AtomicBool,
}

#[async_trait]
impl Provider for Growing {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("fake").unwrap())
    }

    fn display_name(&self) -> &str {
        "Growing"
    }

    fn capabilities(&self) -> Capabilities {
        let always = Capabilities::none().with(Capability::Auth);
        if self.signed_in.load(Ordering::SeqCst) {
            always.with(Capability::Library).with(Capability::Saving)
        } else {
            always
        }
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Cookies]
    }

    fn save_notice(&self) -> Option<String> {
        self.signed_in
            .load(Ordering::SeqCst)
            .then(|| "Saving asks as you.".to_owned())
    }

    async fn playback(&self, track: &TrackId, _: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn sign_in(&self, _: Credentials) -> Result<Account> {
        self.signed_in.store(true, Ordering::SeqCst);
        Ok(Account {
            name: "Somebody".into(),
            avatar_url: None,
            premium: None,
        })
    }

    async fn sign_out(&self) -> Result<()> {
        self.signed_in.store(false, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn what_a_call_changed_is_known_by_the_time_it_answers() {
    let joined = join(Growing::default());
    let remote = &joined.remote;
    let signed_out = Capabilities::none().with(Capability::Auth);
    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(remote.capabilities(), signed_out);
    assert_eq!(remote.save_notice(), None);

    remote
        .sign_in(Credentials::CookieHeader("a=b".into()))
        .await
        .unwrap();
    // No waiting: the change came before the answer.
    assert_eq!(
        remote.capabilities(),
        signed_out
            .clone()
            .with(Capability::Library)
            .with(Capability::Saving)
    );
    assert_eq!(remote.save_notice().as_deref(), Some("Saving asks as you."));

    assert_eq!(remote.sign_out().await, Ok(()));
    assert_eq!(remote.capabilities(), signed_out);
    assert_eq!(remote.save_notice(), None);
}

/// The add-on's end of a link, spoken by hand.
struct ByHand {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    writer: WriteHalf<DuplexStream>,
}

impl ByHand {
    fn new((reader, writer): Ends) -> Self {
        Self {
            lines: BufReader::new(reader).lines(),
            writer,
        }
    }

    async fn say(&mut self, line: &str) {
        self.writer.write_all(line.as_bytes()).await.unwrap();
        self.writer.write_all(b"\n").await.unwrap();
    }

    /// The next message from the other end.
    async fn hear(&mut self) -> Value {
        let line = self.lines.next_line().await.unwrap().expect("a line");
        serde_json::from_str(&line).expect("a message")
    }

    /// The next call's number, having checked its method.
    async fn called(&mut self, method: &str) -> u64 {
        let call = self.hear().await;
        assert_eq!(call["call"], method, "{call}");
        call["id"].as_u64().expect("a number")
    }
}

/// azmusic's end of a link whose other end is spoken by hand.
fn by_hand() -> (RemoteProvider, ByHand) {
    by_hand_with(Arc::new(MemorySecrets::new()))
}

/// The same, keeping the add-on's secret in `secrets`.
fn by_hand_with(secrets: Arc<dyn SecretStore>) -> (RemoteProvider, ByHand) {
    let (ours, theirs) = ends();
    let remote = RemoteProvider::over(manifest(), secrets, ours.0, ours.1);
    (remote, ByHand::new(theirs))
}

#[tokio::test]
async fn what_an_add_on_says_that_is_no_message_is_passed_over() {
    let (remote, mut add_on) = by_hand();
    let asking = tokio::spawn(async move {
        let page = remote.sign_in_page().await;
        (remote, page)
    });
    // A library of the add-on's printed to the wrong place, before and
    // after it said what it is.
    add_on.say("Loading libfoo...").await;
    add_on
        .say(r#"{"hello": {"capabilities": ["search", "auth"]}}"#)
        .await;
    add_on.say("").await;
    add_on.say(r#"["not", "a", "message"]"#).await;
    let id = add_on.called("sign_in_page").await;
    add_on
        .say(&format!(
            r#"{{"id": {}, "ok": "nobody waits for this"}}"#,
            id + 100
        ))
        .await;
    add_on
        .say(&json!({"id": id, "ok": "https://a.example/sign-in"}).to_string())
        .await;
    let (remote, page) = asking.await.unwrap();
    assert_eq!(page.as_deref(), Ok("https://a.example/sign-in"));
    assert_eq!(
        remote.capabilities(),
        Capabilities::none()
            .with(Capability::Search)
            .with(Capability::Auth)
    );
}

#[tokio::test]
async fn an_answer_that_is_not_the_methods_is_refused_in_words() {
    let (remote, mut add_on) = by_hand();
    let remote = Arc::new(remote);
    let ask = |remote: Arc<RemoteProvider>| {
        tokio::spawn(async move { remote.sign_in_page().await.unwrap_err() })
    };
    let unread = |error: &ProviderError| {
        assert!(matches!(error, ProviderError::Incompatible(_)), "{error:?}");
        assert!(!words(error).contains("hunter2"), "{error}");
    };

    // Not a string.
    let asking = ask(remote.clone());
    let id = add_on.called("sign_in_page").await;
    add_on
        .say(&json!({"id": id, "ok": {"hunter2": 1}}).to_string())
        .await;
    let error = asking.await.unwrap();
    unread(&error);
    assert!(words(&error).contains("sign_in_page"), "{error}");

    // Not a page on the web: the window would open it.
    for page in [
        "file:///home/hunter2",
        "javascript:hunter2()",
        "http://a.example/",
    ] {
        let asking = ask(remote.clone());
        let id = add_on.called("sign_in_page").await;
        add_on.say(&json!({"id": id, "ok": page}).to_string()).await;
        unread(&asking.await.unwrap());
    }

    // An error in no shape an error has.
    let asking = ask(remote.clone());
    let id = add_on.called("sign_in_page").await;
    add_on
        .say(&json!({"id": id, "err": "hunter2"}).to_string())
        .await;
    unread(&asking.await.unwrap());

    // Neither an answer nor an error.
    let asking = ask(remote.clone());
    let id = add_on.called("sign_in_page").await;
    add_on.say(&json!({"id": id}).to_string()).await;
    unread(&asking.await.unwrap());

    // And one that is an error is the add-on's to word.
    let asking = ask(remote.clone());
    let id = add_on.called("sign_in_page").await;
    add_on
        .say(&json!({"id": id, "err": "RateLimited"}).to_string())
        .await;
    assert_eq!(asking.await.unwrap(), ProviderError::RateLimited);

    // The same for the link of the other kind of sign-in.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_in_link().await.unwrap_err() })
    };
    let id = add_on.called("sign_in_link").await;
    let link = json!({"url": "file:///x", "code": null, "expires_in": {"secs": 9, "nanos": 0}});
    add_on.say(&json!({"id": id, "ok": link}).to_string()).await;
    unread(&asking.await.unwrap());
}

#[tokio::test]
async fn a_line_too_long_ends_the_link_from_azmusics_end() {
    let (remote, mut add_on) = by_hand();
    let asking = tokio::spawn(async move {
        let answer = remote.home().await;
        (remote, answer)
    });
    add_on.called("home").await;
    // No end of the line is waited for.
    let long = vec![b'a'; LINE_LIMIT + 1];
    let sending = tokio::spawn(async move {
        // It may not all be taken: azmusic stops listening.
        let _ = add_on.writer.write_all(&long).await;
        add_on
    });
    let (remote, answer) = asking.await.unwrap();
    assert_eq!(
        answer,
        Err(ProviderError::Other(
            "The Fake Music add-on stopped before it answered.".into()
        ))
    );
    drop(remote);
    sending.await.unwrap();
}

#[tokio::test]
async fn a_line_too_long_ends_the_link_from_the_add_ons_end() {
    let ((_our_reader, mut our_writer), (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    let serving = tokio::spawn(link.serve(Arc::new(FakeProvider::new()), about()));
    let long = vec![b'a'; LINE_LIMIT + 1];
    let _ = our_writer.write_all(&long).await;
    let error = serving.await.unwrap().expect_err("the link is given up on");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

/// azmusic's end of a link spoken by hand, to an add-on serving the
/// made-up service: the add-on's `hello` has been heard.
async fn to_an_add_on(provider: impl Provider + 'static) -> (ByHand, Value) {
    let (ours, (their_reader, their_writer)) = ends();
    let link = Link::new(their_reader, their_writer);
    tokio::spawn(link.serve(Arc::new(provider), about()));
    let mut azmusic = ByHand::new(ours);
    let hello = azmusic.hear().await;
    (azmusic, hello)
}

#[tokio::test]
async fn hello_comes_first_and_says_what_the_provider_is() {
    let (_azmusic, hello) = to_an_add_on(FakeProvider::new().with_save_notice("Mind.")).await;
    let said = &hello["hello"];
    assert_eq!(said["save_notice"], "Mind.");
    assert_eq!(said["track_url"], "https://fake.example/track/{id}");
    assert_eq!(said["sign_in_methods"], json!(["browser", "cookies"]));
    assert_eq!(
        said["links"][0],
        json!({"host": "fake.example", "path": "/track/", "kind": "track"})
    );
    let capabilities = said["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("search")), "{said}");
    assert!(capabilities.contains(&json!("playlist_editing")), "{said}");
}

#[tokio::test]
async fn a_call_the_add_on_does_not_know_is_answered_and_not_left_waiting() {
    let (mut azmusic, _) = to_an_add_on(FakeProvider::new()).await;
    azmusic
        .say(r#"{"id": 1, "call": "teleport", "args": {"to": "hunter2"}}"#)
        .await;
    let answer = azmusic.hear().await;
    assert_eq!(answer["id"], 1);
    let error = answer["err"]["Other"].as_str().expect("an error in words");
    assert!(
        error.contains("teleport") && !error.contains("hunter2"),
        "{error}"
    );

    // Arguments that are not the method's.
    azmusic
        .say(r#"{"id": 2, "call": "track", "args": {"id": 12}}"#)
        .await;
    assert_eq!(azmusic.hear().await["id"], 2);

    // Noise, a cancel of nothing and an answer to nothing are passed
    // over, and the next call is answered as ever.
    azmusic.say("noise").await;
    azmusic.say(r#"{"cancel": 99}"#).await;
    azmusic.say(r#"{"answer": 99, "ok": null}"#).await;
    azmusic.say(r#"{"id": 3, "call": "sign_out"}"#).await;
    assert_eq!(azmusic.hear().await, json!({"id": 3, "ok": null}));
    azmusic
        .say(r#"{"id": 4, "call": "auth_state", "args": {}}"#)
        .await;
    assert_eq!(azmusic.hear().await, json!({"id": 4, "ok": "SignedOut"}));
    azmusic
        .say(r#"{"id": 5, "call": "lyrics", "args": {"track": "other:1"}}"#)
        .await;
    assert_eq!(
        azmusic.hear().await,
        json!({"id": 5, "err": {"NotFound": "other:1"}})
    );
}

#[tokio::test]
async fn changed_is_said_before_the_answer_and_only_when_something_did() {
    let (mut azmusic, hello) = to_an_add_on(Growing::default()).await;
    assert_eq!(hello["hello"]["capabilities"], json!(["auth"]));

    azmusic.say(r#"{"id": 1, "call": "sign_out"}"#).await;
    assert_eq!(azmusic.hear().await, json!({"id": 1, "ok": null}));

    let sign_in = json!({
        "id": 2, "call": "sign_in", "args": {"credentials": {"CookieHeader": "a=b"}}
    });
    azmusic.say(&sign_in.to_string()).await;
    let changed = azmusic.hear().await;
    assert_eq!(
        changed["changed"]["capabilities"],
        json!(["auth", "library", "saving"])
    );
    assert_eq!(changed["changed"]["save_notice"], "Saving asks as you.");
    assert_eq!(azmusic.hear().await["id"], 2);

    azmusic.say(r#"{"id": 3, "call": "sign_out"}"#).await;
    assert_eq!(
        azmusic.hear().await["changed"]["capabilities"],
        json!(["auth"])
    );
    assert_eq!(azmusic.hear().await, json!({"id": 3, "ok": null}));
}

/// Everything that is logged while the test binary runs.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nothing_a_message_carries_reaches_the_log_or_an_error_of_the_links() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // For every thread, and so for every test running beside this one:
    // tracing settles per place in the code whether anyone listens.
    tracing::subscriber::set_global_default(subscriber).expect("the only one");

    const PASSWORD: &str = "hunter2-the-password";
    const ADDRESS: &str = "https://fake-music.invalid/signed-in?code=hunter2-the-code";
    const TOKEN: &str = "hunter2-the-token";
    let mut said = Vec::new();

    // Sign-ins the made-up service refuses, and one a provider keeps.
    let joined = join(FakeProvider::new().with_pasted_link());
    for credentials in [
        Credentials::Password {
            username: "listener".into(),
            password: PASSWORD.into(),
        },
        Credentials::Address(ADDRESS.into()),
    ] {
        let error = joined.remote.sign_in(credentials).await.unwrap_err();
        said.push(words(&error));
    }
    let keeper = join_made(|secrets| Arc::new(Keeper { secrets }));
    keeper
        .remote
        .sign_in(Credentials::Token(TOKEN.into()))
        .await
        .unwrap();
    assert_eq!(
        keeper.secrets.load("fake").await,
        Ok(Some(TOKEN.to_owned()))
    );
    said.push(format!("{:?}", keeper.remote.auth_state().await));
    said.push(format!("{:?} {:?}", keeper.remote, joined.remote));

    // The same when the link gives way under a sign-in.
    let (remote, mut add_on) = by_hand();
    let asking = tokio::spawn(async move {
        let credentials = Credentials::Token(TOKEN.into());
        remote.sign_in(credentials).await.unwrap_err()
    });
    add_on.called("sign_in").await;
    add_on.say(&format!("{TOKEN} is not json")).await;
    add_on
        .say(&json!({"ask": 1, "secret": {"set": TOKEN}}).to_string())
        .await;
    add_on.hear().await;
    drop(add_on);
    said.push(words(&asking.await.unwrap()));

    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(logged.contains("sign_in"), "the method is named:\n{logged}");
    for secret in [PASSWORD, "hunter2-the-code", TOKEN, "hunter2"] {
        assert!(!logged.contains(secret), "{secret} was logged:\n{logged}");
        for words in &said {
            assert!(!words.contains(secret), "{secret} was said: {words}");
        }
    }
}
