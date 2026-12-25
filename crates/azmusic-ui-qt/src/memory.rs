// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hands memory that was freed back to the system.
//!
//! The C library keeps what is freed, to hand it out again, and gives the
//! system back only what lies at the very top of a heap. Every thread has
//! a heap of its own, so what one thread freed is of no use to another.
//! mpv reads a streamed song ahead in full on a thread of that song's:
//! ten megabytes and more, freed when the song is closed and then left,
//! still held, in whichever heap that thread was given. Song after song
//! the heaps fill with memory nobody uses (some 12 MB a song, measured on
//! 2026-12-25; `docs/src/contributing/performance.md`).
//!
//! So a little after a song has given way to the next, and once after
//! start-up, the C library is asked to let go of what it holds free. That
//! takes it a few milliseconds and happens on no thread that draws or
//! plays. It is the one thing this module does: no limit on heaps and no
//! timer that runs while nothing changes.

use std::time::Duration;

use azmusic_core::{App, Event, PlayerSnapshot};
use azmusic_model::TrackId;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

/// How long after start-up: the first pages have been read by then, and
/// reading a page frees many times what the page keeps.
const AFTER_START: Duration = Duration::from_secs(20);

/// How long after one song gave way to another. The song before is
/// closed by then; a change straight after this one puts it off again.
const AFTER_A_SONG: Duration = Duration::from_secs(10);

/// Starts handing freed memory back, where the C library can.
pub(crate) fn keep_handing_back(app: &App, runtime: &Handle) {
    if !can_hand_back() {
        return;
    }
    let mut events = app.subscribe();
    let mut playing = track_of(&app.snapshot());
    runtime.spawn(async move {
        let mut due = Some(Instant::now() + AFTER_START);
        loop {
            let event = match due {
                Some(at) => match tokio::time::timeout_at(at, events.recv()).await {
                    Ok(event) => event,
                    Err(_) => {
                        due = None;
                        let began = std::time::Instant::now();
                        hand_back();
                        tracing::debug!(took = ?began.elapsed(), "freed memory handed back to the system");
                        continue;
                    }
                },
                None => events.recv().await,
            };
            match event {
                Ok(Event::Player(snapshot)) => {
                    if changed(&mut playing, track_of(&snapshot)) {
                        due = Some(Instant::now() + AFTER_A_SONG);
                    }
                }
                Ok(_) => {}
                // Whatever was missed, a song may have changed in it.
                Err(RecvError::Lagged(_)) => due = Some(Instant::now() + AFTER_A_SONG),
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// The track a snapshot has loaded.
fn track_of(snapshot: &PlayerSnapshot) -> Option<TrackId> {
    snapshot.track.as_ref().map(|track| track.id.clone())
}

/// Notes which track is loaded now, and says whether that is another
/// than before. The same track loaded again is a change too, but the
/// core says nothing that tells the two apart, and it frees little.
fn changed(playing: &mut Option<TrackId>, now: Option<TrackId>) -> bool {
    if *playing == now {
        return false;
    }
    *playing = now;
    true
}

/// Whether this C library has a way to give freed memory back.
const fn can_hand_back() -> bool {
    cfg!(all(target_os = "linux", target_env = "gnu"))
}

/// Asks the C library to give the system what it holds free.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
fn hand_back() {
    // SAFETY: `malloc_trim` takes no pointer and may be called from any
    // thread at any time; it takes the allocator's own locks, as every
    // `malloc` and `free` does.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Another C library keeps its own counsel.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn hand_back() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(raw: &str) -> Option<TrackId> {
        let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
        Some(TrackId::new(provider, raw).expect("a track id"))
    }

    #[test]
    fn only_another_track_is_a_change() {
        let mut playing = None;
        assert!(!changed(&mut playing, None));
        assert!(changed(&mut playing, id("a")));
        assert!(!changed(&mut playing, id("a")));
        assert!(changed(&mut playing, id("b")));
        assert!(changed(&mut playing, None));
        assert_eq!(playing, None);
    }

    #[test]
    fn handing_back_leaves_the_heap_usable() {
        let before: Vec<Vec<u8>> = (0..64).map(|n| vec![n; 64 * 1024]).collect();
        drop(before);
        hand_back();
        let after: Vec<u8> = vec![7; 1024 * 1024];
        assert_eq!(
            after.iter().map(|&b| usize::from(b)).sum::<usize>(),
            7 * 1024 * 1024
        );
    }
}
