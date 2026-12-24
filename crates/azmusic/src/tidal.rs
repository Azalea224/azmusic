// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looks after the Tidal source: says where the program is that plays for
//! it, and which application to ask Tidal in the name of.
//!
//! The core only keeps the id the user named, and the provider knows
//! nothing of settings; this task is what joins the two, as `local.rs`
//! does for folders.

use std::sync::Arc;

use azmusic_core::{App, Command, Event};
use azmusic_provider::{Provider, SecretStore};
use azmusic_provider_tidal::{PLAYER_ADDRESS, PROVIDER_ID, PlayerPlaces, TidalProvider};
use tokio::sync::broadcast::error::RecvError;

/// The id of the application azmusic itself is registered as with Tidal.
/// There is none: registering one means accepting Tidal's terms, which is
/// the owner's to do. It must never be one that was given to somebody
/// else's program, Tidal's own above all.
const CLIENT_ID: Option<&str> = None;

/// Names an application for one run, in place of the settings' and of
/// [`CLIENT_ID`].
const CLIENT_ID_ENV: &str = "AZMUSIC_TIDAL_CLIENT_ID";

/// Where TIDAL Hi-Fi answers, for whoever has given it another port.
const PLAYER_ENV: &str = "AZMUSIC_TIDAL_HIFI";

/// The source, with the application azmusic came with and TIDAL Hi-Fi to
/// play. It keeps nothing and asks nothing until it is switched on.
pub(crate) fn source(secrets: Arc<dyn SecretStore>) -> Arc<TidalProvider> {
    let player = std::env::var(PLAYER_ENV).ok();
    let player = player
        .as_deref()
        .filter(|address| !address.trim().is_empty());
    Arc::new(
        TidalProvider::new(CLIENT_ID.map(str::to_owned), secrets).with_player(
            player.unwrap_or(PLAYER_ADDRESS),
            PlayerPlaces::of_this_desktop(),
        ),
    )
}

/// The application the user named: for this run in the environment, or
/// in the settings.
fn named(environment: Option<String>, app: &App) -> Option<String> {
    environment.filter(|id| !id.trim().is_empty()).or_else(|| {
        app.settings()
            .sources
            .applications
            .get(PROVIDER_ID)
            .cloned()
    })
}

/// Tells the source which application to use as things stand, and says
/// whether that is another one than before. Done once before anything
/// asks the source who is signed in, so that a start-up does not begin
/// by saying that nobody is.
pub(crate) async fn tell(app: &App, tidal: &TidalProvider) -> bool {
    let environment = std::env::var(CLIENT_ID_ENV).ok();
    tidal.set_client_id(named(environment, app)).await
}

/// Follows the settings for as long as the application runs.
pub(crate) async fn run(app: App, tidal: Arc<TidalProvider>) {
    let mut events = app.subscribe();
    loop {
        if tell(&app, &tidal).await {
            // Whether it can be used at all, and who is signed in to it,
            // may both be otherwise now.
            if app.dispatch(Command::CheckRequirements).await.is_err() {
                break;
            }
            app.refresh_account(tidal.id()).await;
        }
        loop {
            match events.recv().await {
                Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => break,
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use azmusic_audio::NullEngine;
    use azmusic_provider::MemorySecrets;

    use super::*;

    #[tokio::test]
    async fn the_environment_names_an_application_before_the_settings_do() {
        let tidal = source(Arc::new(MemorySecrets::new()));
        let provider = tidal.id().clone();
        let app = App::new([tidal as Arc<dyn Provider>], Arc::new(NullEngine::new()));
        assert_eq!(named(None, &app), None);
        app.dispatch(Command::SetSourceApplication {
            provider,
            id: "mine".into(),
        })
        .await
        .unwrap();
        assert_eq!(named(None, &app).as_deref(), Some("mine"));
        assert_eq!(named(Some(" ".into()), &app).as_deref(), Some("mine"));
        assert_eq!(named(Some("once".into()), &app).as_deref(), Some("once"));
    }
}
