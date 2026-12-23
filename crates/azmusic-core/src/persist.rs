// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writing the settings to disk as they change.

use std::time::Duration;

use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::{App, Event, Settings, SettingsFile};

/// Saves the settings to `file` whenever they change, until the
/// application closes.
///
/// A change is written once `quiet` has passed with no further change, so
/// dragging the volume slider is one write, not one for every step. What
/// that leaves unwritten when the application closes is the caller's to
/// save: see [`save_if_changed`].
pub async fn keep_settings_saved(app: App, file: SettingsFile, quiet: Duration) {
    let mut events = app.subscribe();
    let mut saved = app.settings();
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
        saved = save_if_changed(&file, &saved, app.settings()).await;
        if closed {
            return;
        }
    }
}

/// Writes `now` to `file` unless it equals `saved`. Returns what is on
/// disk afterwards as far as is known: `now`, or `saved` if writing failed,
/// so that the next change tries again.
async fn save_if_changed(file: &SettingsFile, saved: &Settings, now: Settings) -> Settings {
    if &now == saved {
        return now;
    }
    let (target, settings) = (file.clone(), now.clone());
    // A small file, but still a disk write: keep it off the async workers.
    let written = tokio::task::spawn_blocking(move || target.save(&settings)).await;
    match written {
        Ok(Ok(())) => {
            tracing::debug!(path = %file.path().display(), "saved the settings");
            now
        }
        Ok(Err(error)) => {
            tracing::warn!(path = %file.path().display(), %error, "could not save the settings");
            saved.clone()
        }
        Err(error) => {
            tracing::warn!(%error, "saving the settings was interrupted");
            saved.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use azmusic_audio::NullEngine;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;
    use crate::Command;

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
        tokio::time::sleep(Duration::from_millis(200)).await;
        let on_disk = file.load();
        assert_eq!(on_disk.playback.volume, 0.5);
        assert!(!on_disk.playback.autoplay);

        saver.abort();
        let _ = std::fs::remove_dir_all(&directory);
    }
}
