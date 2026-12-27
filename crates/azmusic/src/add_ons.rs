// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Add-on sources: the music sources that are programs of their own,
//! installed apart from azmusic (decision record 14).
//!
//! Finding one reads its `source.toml` and nothing more. Its program is
//! started by the provider that stands for it, the first time the core
//! asks it something. The core asks nothing of a source whose notice
//! the user has not agreed to, and of one that is switched off only
//! what a song needs that was queued from it before: such a song still
//! plays, and that starts the program of a source that is off.
//!
//! So this task does not end programs. It tells each provider whether
//! its source is on, as azmusic starts and whenever the settings
//! change, and the provider does the rest
//! (`RemoteProvider::set_switched_on`): switched off with nothing
//! waiting for it, the program is ended at once; started or still
//! answering while off, it is ended once nothing has been asked of it
//! for three minutes. A source that is off runs nothing for longer
//! than that.

use std::sync::Arc;

use azmusic_core::{App, Event};
use azmusic_provider::{Provider, SecretStore};
use azmusic_provider_remote::{RemoteProvider, find, folders_of_this_desktop};
use tokio::sync::broadcast::error::RecvError;

/// The add-on sources installed on this computer, but for any that has
/// the id of a source azmusic brings itself.
pub(crate) fn installed(
    built_in: &[Arc<dyn Provider>],
    secrets: &Arc<dyn SecretStore>,
) -> Vec<Arc<RemoteProvider>> {
    let taken: Vec<_> = built_in
        .iter()
        .map(|provider| provider.id().clone())
        .collect();
    find(&folders_of_this_desktop(), &taken)
        .into_iter()
        .map(|manifest| {
            tracing::info!(
                id = %manifest.id,
                version = %manifest.version,
                folder = %manifest.folder.display(),
                "found an add-on source"
            );
            Arc::new(RemoteProvider::new(manifest, secrets.clone()))
        })
        .collect()
}

/// Tells every add-on whether its source is switched on, now and
/// whenever the settings change.
pub(crate) async fn run(app: App, add_ons: Vec<Arc<RemoteProvider>>) {
    if add_ons.is_empty() {
        return;
    }
    // Listening first, so that no change falls between the two.
    let mut events = app.subscribe();
    tell_how_they_stand(&app, &add_ons).await;
    loop {
        match events.recv().await {
            Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                tell_how_they_stand(&app, &add_ons).await;
            }
            Ok(_) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

/// Telling a provider what it knows already changes nothing, so this
/// may run at every change of any setting.
async fn tell_how_they_stand(app: &App, add_ons: &[Arc<RemoteProvider>]) {
    let sources = app.sources();
    for add_on in add_ons {
        let on = sources
            .iter()
            .any(|source| source.on && source.id == *add_on.id());
        add_on.set_switched_on(on).await;
    }
}

/// Ends every add-on's program, as azmusic quits, and lets none be
/// started after.
pub(crate) async fn shut_down(add_ons: &[Arc<RemoteProvider>]) {
    for add_on in add_ons {
        add_on.shut_down_for_good().await;
    }
}

/// Ends every add-on's program this instant, with nothing waited for:
/// for when azmusic is about to be ended at once and
/// [`shut_down`] will not run. See `signals.rs`.
pub(crate) fn end_now(add_ons: &[Arc<RemoteProvider>]) {
    for add_on in add_ons {
        add_on.end_now();
    }
}
