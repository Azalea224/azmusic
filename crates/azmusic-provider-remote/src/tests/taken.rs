// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A link that was taken off its provider to be ended is always ended,
//! whatever becomes of whoever took it.
//!
//! With a program that is one: a shell that says nothing, starts a
//! program of its own and does not end when its input closes. The
//! clock is the test's, so that the three minutes a source's program
//! is left idle pass at once; the program is real.

use std::sync::Arc;
use std::time::Duration;

use azmusic_provider::{AuthState, MemorySecrets, Provider};

use super::manifest;
use super::off::settle;
use crate::RemoteProvider;

const MINUTE: Duration = Duration::from_secs(60);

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

/// Waits, for ten seconds of the real clock at most, until nothing of
/// a process group runs.
fn until_gone(group: u32) {
    for _ in 0..1000 {
        if in_group(group).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "the program's group outlived the link: {:?}",
        in_group(group)
    );
}

/// A source that is off, whose program has been started for a song
/// queued before, has been idle for its three minutes and is in the
/// moment it is given to end by itself, which this one does not use:
/// the provider and the program's id.
async fn in_its_last_moment() -> (RemoteProvider, u32) {
    let remote = RemoteProvider::that_stays(manifest(), Arc::new(MemorySecrets::new()));
    remote.set_switched_on(false).await;
    // Asked and given up at once: the program is started, and nothing
    // waits for it.
    tokio::select! {
        biased;
        _ = remote.home() => panic!("this program answers nothing"),
        () = std::future::ready(()) => {}
    }
    let program = remote.process_id().expect("the program runs");
    // By the real clock: the shell takes a moment to start its own.
    for _ in 0..1000 {
        if in_group(program).len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(in_group(program).len(), 2, "the program and its own");

    tokio::time::sleep(3 * MINUTE + Duration::from_secs(1)).await;
    settle().await;
    // Taken off the provider, and not ended yet.
    assert_eq!(remote.process_id(), None);
    assert_eq!(in_group(program).len(), 2, "it ended by itself");
    (remote, program)
}

#[tokio::test(start_paused = true)]
async fn shut_down_ends_a_program_the_idle_task_is_in_the_middle_of_ending() {
    let (remote, program) = in_its_last_moment().await;
    // azmusic quits. The link is no longer the provider's, the task
    // that has it is not stopped, and the program is ended before this
    // comes back, with what it started.
    remote.shut_down().await;
    until_gone(program);
}

#[tokio::test(start_paused = true)]
async fn ended_now_a_program_the_idle_task_is_in_the_middle_of_ending_is_gone() {
    let (remote, program) = in_its_last_moment().await;
    remote.end_now();
    until_gone(program);
}

#[tokio::test(start_paused = true)]
async fn dropped_a_provider_takes_a_program_the_idle_task_is_ending_with_it() {
    let (remote, program) = in_its_last_moment().await;
    drop(remote);
    until_gone(program);
}

#[test]
fn the_idle_task_stopped_in_the_middle_of_ending_a_program_leaves_none() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .expect("a runtime");
    let (remote, program) = runtime.block_on(in_its_last_moment());
    // Every task is stopped where it stands, the one that took the
    // link among them, half way through the moment it was giving the
    // program. Nobody is left who knows of the program but the link
    // itself.
    drop(runtime);
    until_gone(program);
    // The provider finds nothing to end, and is not needed for it.
    remote.end_now();
    drop(remote);
}

#[tokio::test(start_paused = true)]
async fn no_program_is_started_once_azmusic_quits() {
    let remote = Arc::new(RemoteProvider::that_stays(
        manifest(),
        Arc::new(MemorySecrets::new()),
    ));
    // As azmusic starts, the add-on is asked who is signed in, and
    // azmusic quits before it has said.
    let asking = tokio::spawn({
        let remote = remote.clone();
        async move { remote.auth_state().await }
    });
    settle().await;
    let program = remote.process_id().expect("the program runs");
    remote.shut_down_for_good().await;
    until_gone(program);
    settle().await;
    let again = remote.process_id();
    remote.end_now();
    assert_eq!(again, None, "a program was started after the shut down");
    assert_eq!(asking.await.expect("it answers"), AuthState::SignedOut);

    // Nor does anything asked later start one, or wait.
    remote.home().await.expect_err("nobody is there to ask");
    remote.sign_out().await.expect("azmusic forgets by itself");
    assert_eq!(remote.process_id(), None);
}
