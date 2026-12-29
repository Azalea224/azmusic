// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looks after the local files source: tells it which folders the
//! settings name, and tells the core how its look through them stands.
//!
//! The core only keeps the folders, and the provider knows nothing of
//! settings; this task is what joins the two.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use azmusic_core::{App, Command, Event};
use azmusic_provider::Provider;
use azmusic_provider_local::{LocalFiles, PROVIDER_ID, ScanStatus};
use tokio::sync::broadcast::error::RecvError;

/// The least time between two reports of a look through the folders. A
/// big library would otherwise have the settings redrawn for every few
/// files read.
const BETWEEN_NOTES: Duration = Duration::from_millis(300);

/// Where the provider keeps what it read, from one run to the next:
/// `$XDG_CACHE_HOME/azmusic/local`, or the same under `~/.cache`.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    cache_of(PROVIDER_ID)
}

/// The folder a source may keep things in that can be fetched or read
/// again: one of its own under `$XDG_CACHE_HOME/azmusic`, or the same
/// under `~/.cache`.
pub(crate) fn cache_of(source: &str) -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let cache = set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?;
    Some(cache.join("azmusic").join(source))
}

/// Tells the provider the folders the settings name, and whether the source
/// is switched on: one that is off looks through none of them. Says how many
/// it does look through.
fn tell(app: &App, local: &LocalFiles) -> usize {
    let on = app
        .sources()
        .iter()
        .any(|source| source.on && source.id.as_str() == PROVIDER_ID);
    let folders = folders(app);
    let named = folders.len();
    // Both do nothing when that is what it was told before.
    if on {
        local.set_folders(folders);
        named
    } else {
        local.switch_off(folders);
        0
    }
}

/// The folders to play from as the settings stand.
fn folders(app: &App) -> Vec<PathBuf> {
    app.settings()
        .sources
        .folders
        .get(PROVIDER_ID)
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect()
}

/// How a look through the folders stands, in a sentence for the
/// settings. Nothing with no folders: the settings say that themselves.
fn note(status: &ScanStatus, folders: usize) -> String {
    if folders == 0 {
        return String::new();
    }
    if status.scanning {
        return match status.looked_at {
            0 => "Looking through the folders...".to_owned(),
            files => format!("Looking through the folders: {files} files so far..."),
        };
    }
    let mut note = match status.tracks {
        0 => "No music was found in the folders.".to_owned(),
        1 => "1 song.".to_owned(),
        songs => format!("{songs} songs."),
    };
    match status.unreadable {
        0 => {}
        1 => note.push_str(" 1 file or folder could not be read."),
        files => note.push_str(&format!(" {files} files or folders could not be read.")),
    }
    match status.missing.len() {
        0 => {}
        1 => note.push_str(" 1 of the folders is not there or cannot be read."),
        gone => note.push_str(&format!(
            " {gone} of the folders are not there or cannot be read."
        )),
    }
    note
}

/// Runs for as long as the application does.
pub(crate) async fn run(app: App, local: Arc<LocalFiles>) {
    let source = local.id().clone();
    let mut events = app.subscribe();
    let mut status = local.subscribe();
    let mut named = tell(&app, &local);
    let mut scanning = local.status().scanning;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                    named = tell(&app, &local);
                }
                Ok(_) => {}
                Err(RecvError::Closed) => break,
            },
            changed = status.changed() => {
                if changed.is_err() {
                    break;
                }
                let now = status.borrow_and_update().clone();
                let said = Command::SetSourceNote {
                    provider: source.clone(),
                    note: note(&now, named),
                };
                if app.dispatch(said).await.is_err() {
                    break;
                }
                if scanning && !now.scanning {
                    // What can be played is up to date: pages of it
                    // fetched before this are not.
                    let refreshed = Command::NoteSourceRefreshed(source.clone());
                    if app.dispatch(refreshed).await.is_err() {
                        break;
                    }
                }
                scanning = now.scanning;
                tokio::time::sleep(BETWEEN_NOTES).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use azmusic_audio::NullEngine;
    use azmusic_model::{ProviderId, Track};
    use azmusic_provider::LibrarySection;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    /// A second of silence.
    fn sound() -> Vec<u8> {
        let mut file = b"RIFF\x64\x1f\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        file.extend(b"\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x40\x1f\0\0");
        file.resize(file.len() + 8000, 0x80);
        file
    }

    async fn until(what: &str, mut is_so: impl AsyncFnMut() -> bool) {
        let waited = tokio::time::timeout(Duration::from_secs(10), async {
            while !is_so().await {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        assert!(waited.await.is_ok(), "waited in vain until {what}");
    }

    #[tokio::test]
    async fn a_queued_song_plays_after_its_source_was_switched_off() {
        let scratch = std::env::temp_dir().join(format!("azmusic-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let music = scratch.join("music");
        std::fs::create_dir_all(&music).expect("creates");
        for name in ["one.wav", "two.wav", "three.wav"] {
            std::fs::write(music.join(name), sound()).expect("writes");
        }
        let local = Arc::new(LocalFiles::new(Some(scratch.join("cache"))));
        let id = local.id().clone();
        let engine = Arc::new(NullEngine::new());
        let app = App::new(
            [
                Arc::new(FakeProvider::new()) as Arc<dyn Provider>,
                local.clone(),
            ],
            engine.clone(),
        );
        let task = tokio::spawn(run(app.clone(), local.clone()));
        tokio::task::yield_now().await;
        let switch = async |provider: &ProviderId, on: bool| {
            let provider = provider.clone();
            let switched = Command::SetSourceEnabled { provider, on };
            app.dispatch(switched).await.expect("switches");
        };
        app.dispatch(Command::SetSourceFolders {
            provider: id.clone(),
            folders: vec![music.display().to_string()],
        })
        .await
        .expect("takes the folder");
        switch(&id, true).await;
        let songs = async || {
            let listed = app.library(&id, LibrarySection::Tracks).await;
            let listed = listed.unwrap_or_default().into_iter();
            listed
                .filter_map(|item| item.track().cloned())
                .collect::<Vec<_>>()
        };
        until("the songs are found", async || songs().await.len() == 3).await;
        let tracks = songs().await;
        let play = Command::PlayTracks {
            tracks: tracks.clone(),
            start: 0,
        };
        app.dispatch(play).await.expect("plays");
        let plays = |track: &Track| {
            let file = format!("/{}.wav", track.title);
            engine.loaded_url().is_some_and(|url| url.ends_with(&file))
        };
        until("the first plays", async || plays(&tracks[0])).await;

        switch(&id, false).await;
        until("nothing is listed", async || {
            local.library(LibrarySection::Tracks).await == Ok(Vec::new())
        })
        .await;
        // The one after the next, since the next may have been looked for
        // while the source was on.
        app.dispatch(Command::Next).await.expect("goes on");
        app.dispatch(Command::Next).await.expect("goes on");
        until("the third plays", async || plays(&tracks[2])).await;

        task.abort();
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_look_through_the_folders_is_told_in_a_sentence() {
        let mut status = ScanStatus {
            scanning: true,
            ..ScanStatus::default()
        };
        assert_eq!(note(&status, 0), "");
        assert_eq!(note(&status, 1), "Looking through the folders...");
        status.looked_at = 150;
        assert_eq!(
            note(&status, 1),
            "Looking through the folders: 150 files so far..."
        );
        status.scanning = false;
        assert_eq!(note(&status, 1), "No music was found in the folders.");
        status.tracks = 1;
        assert_eq!(note(&status, 1), "1 song.");
        status.tracks = 1204;
        status.unreadable = 2;
        status.missing = vec!["/gone".into()];
        assert_eq!(
            note(&status, 2),
            "1204 songs. 2 files or folders could not be read. \
             1 of the folders is not there or cannot be read."
        );
    }
}
