// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Add-on sources: the music sources that are programs of their own,
//! installed apart from azmusic (decision record 14).
//!
//! Finding one reads its `source.toml` and nothing more. Its program is
//! started by the provider that stands for it, the first time the core
//! asks it something, which the core does only of a source that is
//! switched on and whose notice the user has agreed to. This task ends
//! the program again when its source is switched off, so that a source
//! that is off is not only asked nothing but runs nothing.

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

/// Ends the program of every add-on whose source is switched off, now
/// and whenever the settings change.
pub(crate) async fn run(app: App, add_ons: Vec<Arc<RemoteProvider>>) {
    if add_ons.is_empty() {
        return;
    }
    let mut events = app.subscribe();
    loop {
        match events.recv().await {
            Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                end_those_off(&app, &add_ons).await;
            }
            Ok(_) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

async fn end_those_off(app: &App, add_ons: &[Arc<RemoteProvider>]) {
    let sources = app.sources();
    for add_on in add_ons {
        let on = sources
            .iter()
            .any(|source| source.on && source.id == *add_on.id());
        if !on && add_on.process_id().is_some() {
            tracing::info!(id = %add_on.id(), "ending the program of an add-on that is switched off");
            add_on.shut_down().await;
        }
    }
}

/// Ends every add-on's program, as azmusic quits.
pub(crate) async fn shut_down(add_ons: &[Arc<RemoteProvider>]) {
    for add_on in add_ons {
        add_on.shut_down().await;
    }
}
