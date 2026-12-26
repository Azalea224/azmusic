// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! An add-on as it is on a desktop: a program in a folder of its own,
//! found by its `source.toml`, started, asked, started again and ended.
//!
//! The program is this crate's own `azmusic-fake-source`, the made-up
//! service behind the link. Nothing here touches a network.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use azmusic_model::ProviderId;
use azmusic_provider::testkit::{FakeProvider, check_account, check_conformance};
use azmusic_provider::{
    AuthState, Capabilities, Capability, MemorySecrets, Provider, ProviderError, SignInMethod,
};
use azmusic_provider_remote::{RemoteProvider, SOURCE_FILE, find};

/// The program the test starts, built beside it.
const PROGRAM: &str = env!("CARGO_BIN_EXE_azmusic-fake-source");

/// The one copy of the program that the tests running now share, and
/// how many they are.
///
/// A file that anything has open for writing cannot be run ("Text file
/// busy"), and a program that is just being started holds, for a
/// moment, every file its parent has open. So a test that copied the
/// program for itself while another test started one would now and then
/// find its own copy refused: once in some twenty runs with six of
/// these side by side. The copy is therefore made while no other test
/// is under way, and each test's add-on gets a hard link to it, which
/// opens nothing.
struct Shared {
    tests: usize,
    folder: Option<PathBuf>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    tests: 0,
    folder: None,
});

fn shared() -> MutexGuard<'static, Shared> {
    SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A folder of the test's own, gone when the test is. Making one is the
/// first thing a test does: see [`Shared`].
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let ours = format!("azmusic-remote-process-{}", std::process::id());
        let path = std::env::temp_dir().join(format!("{ours}-{made}"));
        std::fs::create_dir_all(&path).expect("a scratch folder");

        let mut shared = shared();
        shared.tests += 1;
        if shared.folder.is_none() {
            let folder = std::env::temp_dir().join(format!("{ours}-program"));
            std::fs::create_dir_all(&folder).expect("a folder for the program");
            std::fs::copy(PROGRAM, folder.join("azmusic-fake-source"))
                .expect("the program is copied");
            shared.folder = Some(folder);
        }
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let mut shared = shared();
        shared.tests = shared.tests.saturating_sub(1);
        if shared.tests == 0
            && let Some(folder) = shared.folder.take()
        {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// An add-on in `sources/fake-music`: the program, its description, and
/// the file that has the program start a helper of its own, which says
/// whether the helper holds the program's output open.
fn install(sources: &Path) {
    install_with(sources, "");
}

fn install_with(sources: &Path, helper: &str) {
    let folder = sources.join("fake-music");
    std::fs::create_dir_all(&folder).expect("the add-on's folder");
    let program = shared()
        .folder
        .as_ref()
        .expect("a test makes its scratch folder first")
        .join("azmusic-fake-source");
    std::fs::hard_link(program, folder.join("azmusic-fake-source"))
        .expect("the program is linked into the add-on's folder");
    std::fs::write(folder.join("with-helper"), helper).expect("the marker is written");
    let description = r#"
        id = "fake"
        name = "Fake Music"
        version = "0.1.0"
        protocol = 1
        program = "azmusic-fake-source"
        notice = "Fake Music is not a real service."

        capabilities = ["search", "auth"]
        sign_in_methods = ["cookies"]
    "#;
    std::fs::write(folder.join(SOURCE_FILE), description).expect("the description is written");
}

/// The programs that are in the process group `group` and have not
/// ended: their ids.
fn in_group(group: u32) -> Vec<u32> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("/proc").flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // After the name, which may have anything in it: the state, the
        // parent and the group.
        let Some((_, rest)) = stat.rsplit_once(") ") else {
            continue;
        };
        let mut fields = rest.split(' ');
        let (state, _parent, its_group) = (fields.next(), fields.next(), fields.next());
        if its_group == Some(group.to_string().as_str()) && state != Some("Z") {
            found.push(id);
        }
    }
    found
}

/// Waits, for ten seconds at most, until `is_so`.
async fn until(what: &str, is_so: impl Fn() -> bool) {
    for _ in 0..1000 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited ten seconds for {what}");
}

/// Waits until nothing of a process group is left: neither a program
/// running in it nor its leader waiting to be collected.
async fn until_gone(group: u32) {
    until("the add-on's process group to end", || {
        in_group(group).is_empty()
    })
    .await;
    until("the add-on's program to be collected", || {
        !Path::new(&format!("/proc/{group}")).exists()
    })
    .await;
}

fn words(error: &ProviderError) -> String {
    error.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_add_ons_program_is_started_asked_started_again_and_ended() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install(&sources);

    // Found by its description, unless azmusic has that source built in.
    let fake = ProviderId::new("fake").unwrap();
    assert_eq!(find(std::slice::from_ref(&sources), &[fake]), []);
    let mut found = find(std::slice::from_ref(&sources), &[]);
    assert_eq!(found.len(), 1);
    let manifest = found.remove(0);
    assert_eq!(
        manifest.program,
        sources.join("fake-music/azmusic-fake-source")
    );

    let secrets = Arc::new(MemorySecrets::new());
    let remote = RemoteProvider::new(manifest, secrets);
    let track = FakeProvider::new().tracks()[0].id.clone();

    // Nothing runs for having been found: what the source is comes from
    // its file.
    assert_eq!(remote.process_id(), None);
    assert_eq!(remote.display_name(), "Fake Music");
    assert_eq!(
        remote.notice().as_deref(),
        Some("Fake Music is not a real service.")
    );
    assert_eq!(
        remote.capabilities(),
        Capabilities::none()
            .with(Capability::Search)
            .with(Capability::Auth)
    );
    assert_eq!(remote.track_url(&track), None);

    // The first thing asked starts it, as the leader of a group of its
    // own, and it says what it is.
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);
    let first = remote.process_id().expect("the program runs");
    assert_ne!(first, std::process::id());
    let group = in_group(first);
    assert!(group.contains(&first), "{group:?}");
    assert_eq!(group.len(), 2, "the program and its helper: {group:?}");
    assert_eq!(remote.capabilities(), FakeProvider::new().capabilities());
    assert_eq!(remote.sign_in_methods(), [SignInMethod::Cookies]);
    assert_eq!(
        remote.track_url(&track),
        Some(format!("https://fake.example/track/{}", track.raw()))
    );
    let environment = std::fs::read(format!("/proc/{first}/environ")).expect("its environment");
    assert!(
        environment
            .split(|byte| *byte == 0)
            .any(|entry| entry == b"AZMUSIC_SOURCE_PROTOCOL=1"),
        "the program is told which link is spoken"
    );

    // It is the made-up service, by the rules every provider is held to.
    check_conformance(&remote, &track).await;
    check_account(&remote, FakeProvider::credentials(), &track).await;
    assert_eq!(remote.process_id(), Some(first));

    // Shut down, it ends with what it started, and the next thing asked
    // starts it again at once.
    remote.shut_down().await;
    assert_eq!(remote.process_id(), None);
    until_gone(first).await;
    let started = Instant::now();
    remote.track(&track).await.expect("it was started again");
    let second = remote.process_id().expect("the program runs");
    assert_ne!(second, first);
    assert_eq!(in_group(second).len(), 2);

    // Ended behind azmusic's back, it fails what is asked in words, its
    // helper goes with it, and it is not started again at once.
    let leader = rustix::process::Pid::from_raw(second.cast_signed()).expect("an id");
    rustix::process::kill_process(leader, rustix::process::Signal::KILL).expect("it is ended");
    let error = remote.track(&track).await.expect_err("nobody answers");
    assert!(
        words(&error).contains("The Fake Music add-on stopped"),
        "{error}"
    );
    until_gone(second).await;
    let error = remote.track(&track).await.expect_err("nobody answers");
    assert_eq!(
        words(&error),
        "The Fake Music add-on stopped. azmusic starts it again in a few seconds."
    );
    assert_eq!(remote.process_id(), None);
    assert_eq!(remote.auth_state().await, AuthState::SignedOut);

    // Ten seconds after it was last started, it is started again.
    tokio::time::sleep(Duration::from_millis(10_200).saturating_sub(started.elapsed())).await;
    remote.track(&track).await.expect("it was started again");
    let third = remote.process_id().expect("the program runs");
    assert!(third != second && third != first);
    assert_eq!(in_group(third).len(), 2);

    // Dropped, nothing of it is left running.
    drop(remote);
    until_gone(third).await;
}

#[test]
fn dropped_where_no_runtime_is_at_hand_the_program_is_ended_all_the_same() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install(&sources);
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    let remote = RemoteProvider::new(manifest, Arc::new(MemorySecrets::new()));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime");
    assert_eq!(runtime.block_on(remote.auth_state()), AuthState::SignedOut);
    let program = remote.process_id().expect("the program runs");
    assert_eq!(in_group(program).len(), 2);

    // As when the last owner lets go of it on a thread of its own.
    drop(remote);
    for _ in 0..1000 {
        if in_group(program).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the add-on's process group outlived what started it");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_ended_is_noticed_though_its_output_stays_open() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install_with(&sources, "holds-output");
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    let remote = RemoteProvider::new(manifest, Arc::new(MemorySecrets::new()));
    let track = FakeProvider::new().tracks()[0].id.clone();

    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");
    assert_eq!(in_group(program).len(), 2);

    // The program ends and its helper lives on, holding the output the
    // link is read from: no end of it comes.
    let leader = rustix::process::Pid::from_raw(program.cast_signed()).expect("an id");
    rustix::process::kill_process(leader, rustix::process::Signal::KILL).expect("it is ended");
    until("the program to end", || {
        !in_group(program).contains(&program)
    })
    .await;
    assert_eq!(in_group(program).len(), 1, "the helper is still there");

    // The next thing asked finds out, instead of waiting two minutes
    // for an answer.
    let asked = tokio::time::timeout(Duration::from_secs(5), remote.track(&track));
    let error = asked
        .await
        .expect("no waiting")
        .expect_err("nobody answers");
    assert!(
        words(&error).contains("The Fake Music add-on stopped"),
        "{error}"
    );
    until_gone(program).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_ends_under_a_call_fails_it_soon_though_its_output_stays_open() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install_with(&sources, "holds-output");
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    let remote = Arc::new(RemoteProvider::new(
        manifest,
        Arc::new(MemorySecrets::new()),
    ));
    let track = FakeProvider::new().tracks()[0].id.clone();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");
    let leader = rustix::process::Pid::from_raw(program.cast_signed()).expect("an id");

    // Held still, the program answers nothing: a call waits.
    rustix::process::kill_process(leader, rustix::process::Signal::STOP).expect("it is stopped");
    let asking = {
        let (remote, track) = (remote.clone(), track.clone());
        tokio::spawn(async move { remote.track(&track).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!asking.is_finished());

    // It ends, and its helper holds the output the link is read from:
    // no end of it comes. The call is not left to wait its two minutes.
    let ended = Instant::now();
    rustix::process::kill_process(leader, rustix::process::Signal::KILL).expect("it is ended");
    let error = tokio::time::timeout(Duration::from_secs(20), asking)
        .await
        .expect("the wait ends soon")
        .unwrap()
        .expect_err("nobody answers");
    assert_eq!(
        words(&error),
        "The Fake Music add-on stopped before it answered."
    );
    assert!(
        ended.elapsed() < Duration::from_secs(15),
        "{:?}",
        ended.elapsed()
    );
    // The helper went with it, and the program was collected.
    until_gone(program).await;
    assert_eq!(remote.process_id(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switched_off_the_program_is_ended_with_what_it_started() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install(&sources);
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    let remote = RemoteProvider::new(manifest, Arc::new(MemorySecrets::new()));
    let track = FakeProvider::new().tracks()[0].id.clone();

    remote.track(&track).await.expect("the track is known");
    let first = remote.process_id().expect("the program runs");
    assert_eq!(in_group(first).len(), 2, "the program and its helper");

    // Nothing waits for it: it is gone when this comes back, and its
    // helper with it.
    remote.set_switched_on(false).await;
    assert_eq!(remote.process_id(), None);
    until_gone(first).await;

    // A song queued before still plays, which starts the program of a
    // source that is off; and it is there for the next one.
    remote.track(&track).await.expect("it was started again");
    let second = remote.process_id().expect("the program runs");
    assert_ne!(second, first);
    remote.track(&track).await.expect("it answers");
    assert_eq!(remote.process_id(), Some(second));

    // Switched on and off again with nothing waiting, it is ended.
    remote.set_switched_on(true).await;
    assert_eq!(remote.process_id(), Some(second));
    remote.set_switched_on(false).await;
    assert_eq!(remote.process_id(), None);
    until_gone(second).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ended_now_the_program_and_what_it_started_are_gone_with_nothing_waited_for() {
    let scratch = Scratch::new();
    let sources = scratch.0.join("sources");
    install(&sources);
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    let remote = RemoteProvider::new(manifest, Arc::new(MemorySecrets::new()));
    let track = FakeProvider::new().tracks()[0].id.clone();

    // With no program there is nothing to end, which is no trouble.
    remote.end_now();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");
    assert_eq!(in_group(program).len(), 2, "the program and its helper");

    // As azmusic does when it is about to be ended at once: on a thread
    // of no runtime's, and with nothing after it.
    let ending = Instant::now();
    std::thread::scope(|threads| {
        threads.spawn(|| remote.end_now());
    });
    assert!(ending.elapsed() < Duration::from_secs(1), "it waited");
    until("the add-on's process group to end", || {
        in_group(program).is_empty()
    })
    .await;

    // Had azmusic lived, the link would have noticed and the next
    // thing asked would have said so.
    let error = remote.track(&track).await.expect_err("nobody answers");
    assert!(
        words(&error).contains("The Fake Music add-on stopped"),
        "{error}"
    );
    until_gone(program).await;
}

/// An add-on whose program does not end when its input closes: there
/// is nothing gentle that ends it.
fn one_that_stays(scratch: &Scratch) -> RemoteProvider {
    let sources = scratch.0.join("sources");
    install(&sources);
    std::fs::write(sources.join("fake-music/stays"), "").expect("the marker is written");
    let manifest = find(std::slice::from_ref(&sources), &[]).remove(0);
    RemoteProvider::new(manifest, Arc::new(MemorySecrets::new()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shut_down_that_is_given_up_half_way_still_ends_the_program() {
    let scratch = Scratch::new();
    let remote = one_that_stays(&scratch);
    let track = FakeProvider::new().tracks()[0].id.clone();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");
    assert_eq!(in_group(program).len(), 2, "the program and its helper");

    // Whoever shuts it down stops waiting while the program is given
    // its moment to end by itself, which this one does not use.
    let given_up = tokio::time::timeout(Duration::from_millis(300), remote.shut_down()).await;
    assert!(given_up.is_err(), "it ended by itself");
    // The link is no longer the provider's, and the program is gone
    // all the same, with what it started.
    assert_eq!(remote.process_id(), None);
    until_gone(program).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switching_off_that_is_given_up_half_way_still_ends_the_program() {
    let scratch = Scratch::new();
    let remote = one_that_stays(&scratch);
    let track = FakeProvider::new().tracks()[0].id.clone();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");

    let switching = remote.set_switched_on(false);
    let given_up = tokio::time::timeout(Duration::from_millis(300), switching).await;
    assert!(given_up.is_err(), "it ended by itself");
    assert_eq!(remote.process_id(), None);
    until_gone(program).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_is_being_ended_gently_is_ended_at_once_when_azmusic_is() {
    let scratch = Scratch::new();
    let remote = Arc::new(one_that_stays(&scratch));
    let track = FakeProvider::new().tracks()[0].id.clone();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");

    // Its source is switched off, and it is in the moment it is given
    // to end by itself: no longer the link the provider asks through.
    let switching = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.set_switched_on(false).await })
    };
    until("the link to be taken off", || remote.process_id().is_none()).await;
    assert!(in_group(program).contains(&program), "it ended by itself");

    // azmusic is told to end at once. Nothing after this is run, so
    // this has to have ended the program, with nothing waited for.
    let ending = Instant::now();
    std::thread::scope(|threads| {
        threads.spawn(|| remote.end_now());
    });
    until("the add-on's process group to end", || {
        in_group(program).is_empty()
    })
    .await;
    assert!(
        ending.elapsed() < Duration::from_secs(1),
        "it was the moment running out that ended it: {:?}",
        ending.elapsed()
    );
    switching.await.unwrap();
    until_gone(program).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shut_down_ends_a_program_that_something_else_is_ending_gently() {
    let scratch = Scratch::new();
    let remote = Arc::new(one_that_stays(&scratch));
    let track = FakeProvider::new().tracks()[0].id.clone();
    remote.track(&track).await.expect("the track is known");
    let program = remote.process_id().expect("the program runs");

    let switching = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.set_switched_on(false).await })
    };
    until("the link to be taken off", || remote.process_id().is_none()).await;
    assert!(in_group(program).contains(&program), "it ended by itself");

    // azmusic quits: when this comes back the program is ended, though
    // the provider no longer asks through its link.
    let quitting = Instant::now();
    remote.shut_down().await;
    assert!(in_group(program).is_empty(), "{:?}", in_group(program));
    assert!(quitting.elapsed() < Duration::from_secs(1));
    switching.await.unwrap();
    until_gone(program).await;
}
