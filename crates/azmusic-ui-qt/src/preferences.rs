// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings the settings page shows, other than the theme's, which
//! `Theme` has. The core keeps them; this passes changes on and follows.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::path::PathBuf;
use std::pin::Pin;

use azmusic_core::settings::legacy;
use azmusic_core::{AudioQuality, Command, DiscordState, Event, Settings, SettingsFile};
use azmusic_integrations::autostart;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};

/// Where the application this one replaces kept its settings, under the
/// user's configuration directory.
const OLD_SETTINGS: &str = "youtube-music-client/settings.json";

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        /// The user's settings. QML reaches it as the singleton
        /// `Preferences`.
        ///
        /// `settingsFile` is where they are kept. `oldSettingsFound` says
        /// whether the settings of the application this one replaces are
        /// there to import; after an import `imported` is set and
        /// `importNotes` lists what did not carry over, or `importError`
        /// says why it failed. `loginNeedsHelper` says that this desktop
        /// is not one known to start applications at login by itself.
        ///
        /// `audioQuality` is the quality audio is asked for at: `low`,
        /// `normal` or `high`.
        ///
        /// The `discord` properties are the Discord settings and how
        /// showing the song there stands: `discordState` is `unavailable`,
        /// `off`, `waiting`, `searching`, `connected` or `failed`, and
        /// `discordNote` the words that go with the first and the last.
        #[qobject]
        #[qml_element = "Preferences"]
        #[qml_singleton]
        #[qproperty(bool, start_minimized, cxx_name = "startMinimized")]
        #[qproperty(bool, close_to_tray, cxx_name = "closeToTray")]
        #[qproperty(bool, launch_at_login, cxx_name = "launchAtLogin")]
        #[qproperty(bool, software_rendering, cxx_name = "softwareRendering")]
        #[qproperty(bool, login_needs_helper, cxx_name = "loginNeedsHelper")]
        #[qproperty(bool, autoplay)]
        #[qproperty(bool, signed_in_streams, cxx_name = "signedInStreams")]
        #[qproperty(QString, audio_quality, cxx_name = "audioQuality")]
        #[qproperty(bool, report_plays, cxx_name = "reportPlays")]
        #[qproperty(bool, discord_enabled, cxx_name = "discordEnabled")]
        #[qproperty(bool, discord_link, cxx_name = "discordLink")]
        #[qproperty(bool, discord_hidden, cxx_name = "discordHidden")]
        #[qproperty(QString, discord_state, cxx_name = "discordState")]
        #[qproperty(QString, discord_note, cxx_name = "discordNote")]
        #[qproperty(QString, settings_file, cxx_name = "settingsFile")]
        #[qproperty(bool, old_settings_found, cxx_name = "oldSettingsFound")]
        #[qproperty(bool, imported)]
        #[qproperty(QStringList, import_notes, cxx_name = "importNotes")]
        #[qproperty(QString, import_error, cxx_name = "importError")]
        type Preferences = super::PreferencesRust;

        /// Whether to start with the window hidden in the tray.
        #[qinvokable]
        #[cxx_name = "chooseStartMinimized"]
        fn choose_start_minimized(self: Pin<&mut Preferences>, on: bool);

        /// Whether closing the window leaves the music playing, with the
        /// tray icon as the way back.
        #[qinvokable]
        #[cxx_name = "chooseCloseToTray"]
        fn choose_close_to_tray(self: Pin<&mut Preferences>, on: bool);

        /// Whether the windows are drawn with the processor, with no
        /// graphics driver. It is read as azmusic starts, so a change
        /// shows the next time.
        #[qinvokable]
        #[cxx_name = "chooseSoftwareRendering"]
        fn choose_software_rendering(self: Pin<&mut Preferences>, on: bool);

        /// Whether the desktop starts azmusic when the user logs in. The
        /// task that keeps the desktop's autostart entry acts on it, and
        /// puts it back if it cannot.
        #[qinvokable]
        #[cxx_name = "chooseLaunchAtLogin"]
        fn choose_launch_at_login(self: Pin<&mut Preferences>, on: bool);

        /// Whether the queue carries on with similar music when it ends.
        #[qinvokable]
        #[cxx_name = "chooseAutoplay"]
        fn choose_autoplay(self: Pin<&mut Preferences>, on: bool);

        /// Whether audio is fetched as the signed-in account, which hands
        /// the sign-in to the program that finds the streams.
        #[qinvokable]
        #[cxx_name = "chooseSignedInStreams"]
        fn choose_signed_in_streams(self: Pin<&mut Preferences>, on: bool);

        /// The quality audio is asked for at, by the name `audioQuality`
        /// gives it. A name that is none of them changes nothing.
        #[qinvokable]
        #[cxx_name = "chooseAudioQuality"]
        fn choose_audio_quality(self: Pin<&mut Preferences>, name: &QString);

        /// Whether the service is told what is played while signed in, so
        /// that the account's history and its suggestions follow.
        #[qinvokable]
        #[cxx_name = "chooseReportPlays"]
        fn choose_report_plays(self: Pin<&mut Preferences>, on: bool);

        /// Whether the song that plays is shown on the user's Discord
        /// profile.
        #[qinvokable]
        #[cxx_name = "chooseDiscordEnabled"]
        fn choose_discord_enabled(self: Pin<&mut Preferences>, on: bool);

        /// Whether what is shown on Discord carries a link to the song.
        #[qinvokable]
        #[cxx_name = "chooseDiscordLink"]
        fn choose_discord_link(self: Pin<&mut Preferences>, on: bool);

        /// Whether nothing is shown on Discord for the time being, with
        /// the rest left as it is.
        #[qinvokable]
        #[cxx_name = "chooseDiscordHidden"]
        fn choose_discord_hidden(self: Pin<&mut Preferences>, on: bool);

        /// Takes up the settings of the application this one replaces.
        #[qinvokable]
        #[cxx_name = "importOldSettings"]
        fn import_old_settings(self: Pin<&mut Preferences>);
    }

    impl cxx_qt::Threading for Preferences {}
    impl cxx_qt::Initialize for Preferences {}
}

/// Backing data for [`qobject::Preferences`].
#[derive(Debug, Default)]
pub struct PreferencesRust {
    start_minimized: bool,
    close_to_tray: bool,
    launch_at_login: bool,
    software_rendering: bool,
    login_needs_helper: bool,
    autoplay: bool,
    signed_in_streams: bool,
    audio_quality: QString,
    report_plays: bool,
    discord_enabled: bool,
    discord_link: bool,
    discord_hidden: bool,
    discord_state: QString,
    discord_note: QString,
    settings_file: QString,
    old_settings_found: bool,
    imported: bool,
    import_notes: QStringList,
    import_error: QString,
    /// Where the old application's settings would be.
    old_settings: Option<PathBuf>,
}

/// The qualities there are to choose from, each with the name QML knows
/// it by.
const QUALITIES: [(AudioQuality, &str); 3] = [
    (AudioQuality::Low, "low"),
    (AudioQuality::Normal, "normal"),
    (AudioQuality::High, "high"),
];

/// The name QML uses for a quality.
fn quality_name(quality: AudioQuality) -> &'static str {
    QUALITIES
        .iter()
        .find(|(known, _)| *known == quality)
        .map_or("normal", |(_, name)| name)
}

/// The quality QML means by a name.
fn quality_named(name: &str) -> Option<AudioQuality> {
    QUALITIES
        .iter()
        .find(|(_, known)| *known == name)
        .map(|(quality, _)| *quality)
}

fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

impl cxx_qt::Initialize for qobject::Preferences {
    /// Shows the settings, then follows them for as long as the object
    /// lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        if let Some(file) = SettingsFile::in_user_config() {
            let path = file.path().to_string_lossy().into_owned();
            self.as_mut().set_settings_file(QString::from(path));
            let old = file
                .path()
                .parent()
                .and_then(|ours| ours.parent())
                .map(|config_home| config_home.join(OLD_SETTINGS));
            let found = old.as_deref().is_some_and(std::path::Path::is_file);
            self.as_mut().rust_mut().old_settings = old;
            self.as_mut().set_old_settings_found(found);
        }
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        self.as_mut()
            .set_login_needs_helper(!autostart::desktop_starts_entries(&desktop));
        self.as_mut().show(&context.app.settings());
        self.as_mut().show_discord(&context.app.discord());

        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                        let settings = context.app.settings();
                        let queued =
                            qt_thread.queue(move |preferences| preferences.show(&settings));
                        // Queuing fails once the object is destroyed.
                        if queued.is_err() {
                            break;
                        }
                    }
                    Ok(Event::DiscordChanged) => {
                        let discord = context.app.discord();
                        let queued =
                            qt_thread.queue(move |preferences| preferences.show_discord(&discord));
                        if queued.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }
}

impl qobject::Preferences {
    fn show(mut self: Pin<&mut Self>, settings: &Settings) {
        self.as_mut()
            .set_start_minimized(settings.general.start_minimized);
        self.as_mut()
            .set_close_to_tray(settings.general.minimize_to_tray);
        self.as_mut()
            .set_launch_at_login(settings.general.launch_at_login);
        self.as_mut()
            .set_software_rendering(settings.general.software_rendering);
        self.as_mut().set_autoplay(settings.playback.autoplay);
        self.as_mut()
            .set_signed_in_streams(settings.playback.signed_in_streams);
        self.as_mut()
            .set_audio_quality(QString::from(quality_name(settings.playback.audio_quality)));
        self.as_mut()
            .set_report_plays(settings.playback.report_plays);
        self.as_mut().set_discord_enabled(settings.discord.enabled);
        self.as_mut()
            .set_discord_link(settings.discord.show_buttons);
        self.as_mut()
            .set_discord_hidden(settings.discord.hide_listening);
    }

    fn show_discord(mut self: Pin<&mut Self>, discord: &DiscordState) {
        let (state, note) = match discord {
            DiscordState::Unavailable(why) => ("unavailable", why.as_str()),
            DiscordState::Off => ("off", ""),
            DiscordState::Waiting => ("waiting", ""),
            DiscordState::Searching => ("searching", ""),
            DiscordState::Connected => ("connected", ""),
            DiscordState::Failed(problem) => ("failed", problem.as_str()),
        };
        self.as_mut().set_discord_state(QString::from(state));
        self.as_mut().set_discord_note(QString::from(note));
    }

    fn send(context: &'static Context, command: Command) {
        context.runtime.spawn(async move {
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "could not change a setting");
            }
        });
    }

    /// See the bridge declaration.
    pub fn choose_start_minimized(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut general = context.app.settings().general;
            general.start_minimized = on;
            Self::send(context, Command::SetGeneral(general));
        }
    }

    /// See the bridge declaration.
    pub fn choose_close_to_tray(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut general = context.app.settings().general;
            general.minimize_to_tray = on;
            Self::send(context, Command::SetGeneral(general));
        }
    }

    /// See the bridge declaration.
    pub fn choose_software_rendering(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut general = context.app.settings().general;
            general.software_rendering = on;
            Self::send(context, Command::SetGeneral(general));
        }
    }

    /// See the bridge declaration.
    pub fn choose_launch_at_login(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut general = context.app.settings().general;
            general.launch_at_login = on;
            Self::send(context, Command::SetGeneral(general));
        }
    }

    /// See the bridge declaration.
    pub fn choose_autoplay(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            Self::send(context, Command::SetAutoplay(on));
        }
    }

    /// See the bridge declaration.
    pub fn choose_signed_in_streams(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            Self::send(context, Command::SetSignedInStreams(on));
        }
    }

    /// See the bridge declaration.
    pub fn choose_audio_quality(self: Pin<&mut Self>, name: &QString) {
        if let (Some(context), Some(quality)) = (context::get(), quality_named(&name.to_string())) {
            Self::send(context, Command::SetAudioQuality(quality));
        }
    }

    /// See the bridge declaration.
    pub fn choose_report_plays(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            Self::send(context, Command::SetReportPlays(on));
        }
    }

    /// See the bridge declaration.
    pub fn choose_discord_enabled(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut discord = context.app.settings().discord;
            discord.enabled = on;
            Self::send(context, Command::SetDiscord(discord));
        }
    }

    /// See the bridge declaration.
    pub fn choose_discord_link(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut discord = context.app.settings().discord;
            discord.show_buttons = on;
            Self::send(context, Command::SetDiscord(discord));
        }
    }

    /// See the bridge declaration.
    pub fn choose_discord_hidden(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut discord = context.app.settings().discord;
            discord.hide_listening = on;
            Self::send(context, Command::SetDiscord(discord));
        }
    }

    /// Imports the old application's settings. See the bridge
    /// declaration.
    pub fn import_old_settings(self: Pin<&mut Self>) {
        let (Some(context), Some(file)) = (context::get(), self.old_settings.clone()) else {
            return;
        };
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(file)).await;
            let outcome = match read {
                Ok(Ok(json)) => legacy::import_electron(&json)
                    .map_err(|error| format!("The old settings could not be read: {error}")),
                Ok(Err(error)) => Err(format!("The old settings could not be read: {error}")),
                Err(_) => Err("The old settings could not be read.".to_owned()),
            };
            let outcome = match outcome {
                Ok(import) => {
                    let command = Command::ImportSettings(Box::new(import.settings));
                    match context.app.dispatch(command).await {
                        Ok(()) => Ok(import.notes),
                        Err(error) => Err(error.to_string()),
                    }
                }
                Err(error) => Err(error),
            };
            let _ = qt_thread.queue(move |mut preferences| match outcome {
                Ok(notes) => {
                    preferences.as_mut().set_import_error(QString::default());
                    preferences.as_mut().set_import_notes(string_list(&notes));
                    preferences.as_mut().set_imported(true);
                }
                Err(error) => {
                    preferences.as_mut().set_imported(false);
                    preferences.as_mut().set_import_error(QString::from(error));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quality_has_a_name_qml_can_give_back() {
        for quality in [AudioQuality::Low, AudioQuality::Normal, AudioQuality::High] {
            assert_eq!(quality_named(quality_name(quality)), Some(quality));
        }
        assert_eq!(quality_name(AudioQuality::default()), "normal");
        assert_eq!(quality_named("lossless"), None);
        assert_eq!(quality_named(""), None);
    }
}
