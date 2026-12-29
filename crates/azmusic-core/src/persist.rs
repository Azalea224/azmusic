// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writing the settings to disk as they change.

use std::io;
use std::time::Duration;

use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::{App, Command, Event, Settings, SettingsFile};

/// Saves the settings to `file` whenever they change, until the
/// application closes.
///
/// A change is written once `quiet` has passed with no further change, so
/// dragging the volume slider is one write, not one for every step. What
/// that leaves unwritten when the application closes is the caller's to
/// save.
///
/// Where the settings cannot be written the user is told, once until they
/// can be again: every change after that would fail in the same way.
pub async fn keep_settings_saved(app: App, file: SettingsFile, quiet: Duration) {
    let mut events = app.subscribe();
    let mut saved = app.settings();
    let mut told = false;
    loop {
        match events.recv().await {
            // After missed events, check whether anything changed.
            Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {}
            Ok(_) => continue,
            Err(RecvError::Closed) => return,
        }
        let mut deadline = Instant::now() + quiet;
        let closed = loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Err(_) => break false,
                Ok(Ok(Event::SettingsChanged)) => deadline = Instant::now() + quiet,
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) => break true,
            }
        };
        let now = app.settings();
        if now != saved {
            match save(&file, &now).await {
                Ok(()) => {
                    saved = now;
                    told = false;
                }
                // The next change tries again.
                Err(error) if !told => {
                    told = true;
                    let words = format!(
                        "The settings could not be saved: {error}. What you change lasts until \
                         azmusic closes."
                    );
                    if let Err(error) = app.dispatch(Command::ReportError(words)).await {
                        tracing::warn!(%error, "could not tell of it");
                    }
                }
                Err(_) => {}
            }
        }
        if closed {
            return;
        }
    }
}

/// Writes the settings to `file`.
async fn save(file: &SettingsFile, now: &Settings) -> io::Result<()> {
    let (target, settings) = (file.clone(), now.clone());
    // A small file, but still a disk write: keep it off the async workers.
    let written = tokio::task::spawn_blocking(move || target.save(&settings))
        .await
        .unwrap_or_else(|error| Err(io::Error::other(error)));
    match &written {
        Ok(()) => tracing::debug!(path = %file.path().display(), "saved the settings"),
        Err(error) => {
            tracing::warn!(path = %file.path().display(), %error, "could not save the settings");
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use azmusic_audio::NullEngine;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;
    use crate::Command;

    /// How long a disk may take. A write is on the disk before the file is
    /// replaced, and a busy machine has been seen to need a tenth of a
    /// second for one.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// Waits until the file says this.
    async fn says(file: &SettingsFile, line: &str) {
        let read = async {
            // Not with `load`, which would take the file up.
            while !std::fs::read_to_string(file.path()).is_ok_and(|text| text.contains(line)) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = tokio::time::timeout(PATIENCE, read).await;
        assert!(waited.is_ok(), "the file never says {line}");
    }

    /// Waits for the next failure the user is told of.
    async fn told_of(events: &mut tokio::sync::broadcast::Receiver<Event>) -> String {
        let told = async {
            loop {
                if let Event::Error(message) = events.recv().await.expect("the app is there") {
                    return message;
                }
            }
        };
        let told = tokio::time::timeout(PATIENCE, told).await;
        told.expect("the user is told")
    }

    #[tokio::test]
    async fn changes_are_written_after_a_pause() {
        let directory =
            std::env::temp_dir().join(format!("azmusic-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let file = SettingsFile::at(directory.join("settings.toml"));

        let app = App::new(
            [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let saver = tokio::spawn(keep_settings_saved(
            app.clone(),
            file.clone(),
            Duration::from_millis(40),
        ));
        // Let the saver start listening.
        tokio::task::yield_now().await;

        // Things that are not settings write nothing.
        app.dispatch(Command::ShowWindow(None))
            .await
            .expect("works");
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!file.path().exists());

        for volume in [0.9, 0.7, 0.5] {
            app.dispatch(Command::SetVolume(volume))
                .await
                .expect("works");
        }
        app.dispatch(Command::SetAutoplay(false))
            .await
            .expect("works");
        says(&file, "volume = 0.5").await;
        let on_disk = file.load();
        assert_eq!(on_disk.playback.volume, 0.5);
        assert!(!on_disk.playback.autoplay);

        saver.abort();
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn settings_that_cannot_be_saved_are_told_of_once_and_left_alone() {
        let directory =
            std::env::temp_dir().join(format!("azmusic-persist-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        // Something there that can be neither read nor copied.
        let file = SettingsFile::at(directory.join("settings.toml"));
        std::fs::create_dir_all(file.path().join("inside")).expect("creates");

        let app = App::new(
            [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        app.restore(file.load());
        let mut events = app.subscribe();
        let saver = tokio::spawn(keep_settings_saved(
            app.clone(),
            file.clone(),
            Duration::from_millis(5),
        ));
        tokio::task::yield_now().await;
        app.dispatch(Command::SetVolume(0.9)).await.expect("works");
        let told = told_of(&mut events).await;
        assert!(told.contains("left as it is"), "{told}");
        for volume in [0.7, 0.5] {
            app.dispatch(Command::SetVolume(volume))
                .await
                .expect("works");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(file.path().join("inside").is_dir());

        // Out of the way, the next change is written, and a failure after
        // that is told of again.
        std::fs::remove_dir_all(file.path()).expect("removes");
        app.dispatch(Command::SetVolume(0.3)).await.expect("works");
        says(&file, "volume = 0.3").await;
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "told again: {event:?}");
        }
        std::fs::remove_file(file.path()).expect("removes");
        std::fs::create_dir_all(file.path().join("inside")).expect("creates");
        app.dispatch(Command::SetVolume(0.2)).await.expect("works");
        told_of(&mut events).await;

        saver.abort();
        let _ = std::fs::remove_dir_all(&directory);
    }
}
