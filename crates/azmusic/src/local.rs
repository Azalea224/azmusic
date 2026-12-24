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

/// The folders to play from as the settings stand: the ones named there
/// while the source is switched on, and none while it is off, so that a
/// source that is off reads nothing.
fn folders(app: &App) -> Vec<PathBuf> {
    let on = app
        .sources()
        .iter()
        .any(|source| source.on && source.id.as_str() == PROVIDER_ID);
    if !on {
        return Vec::new();
    }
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
    let mut named = folders(&app);
    local.set_folders(named.clone());
    let mut scanning = local.status().scanning;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                    named = folders(&app);
                    // Does nothing when they are the ones it has.
                    local.set_folders(named.clone());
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
                    note: note(&now, named.len()),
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
    use super::*;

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
