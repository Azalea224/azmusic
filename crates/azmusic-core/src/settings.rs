// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! User settings.
//!
//! Stored as TOML in the user's config directory. Every field has a default,
//! so a missing or partial file loads cleanly and new settings can be added
//! without a migration. [`SettingsFile`] reads and writes the file; the core
//! holds the settings while the application runs (`App::settings`).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use azmusic_provider::AudioQuality;
use serde::{Deserialize, Serialize};

use crate::offline::names::is_stem;

/// The slowest and fastest playback speed.
pub const SPEED_RANGE: std::ops::RangeInclusive<f32> = 0.25..=4.0;

/// All user settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Window and startup behaviour.
    pub general: General,
    /// Theme, accent and font size.
    pub appearance: Appearance,
    /// Volume, speed and quality.
    pub playback: PlaybackSettings,
    /// Discord Rich Presence.
    pub discord: Discord,
    /// Which plugins are switched on.
    pub plugins: Plugins,
    /// The music sources: which are switched on, and where local music is.
    pub sources: Sources,
    /// Saving songs to play with no network.
    pub offline: Offline,
}

/// Saving songs to play with no network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Offline {
    /// How good a file to ask for when a song is saved. A wish, as for a
    /// stream: the provider saves the nearest the service lets this
    /// listener have.
    pub quality: AudioQuality,
    /// The ids of the providers whose notice about saving the user has
    /// agreed to (`Provider::save_notice`). Nothing is saved from a
    /// provider that has one until its id is here.
    pub agreed: Vec<String>,
}

impl Default for Offline {
    fn default() -> Self {
        Self {
            // What is kept is listened to many times, and is fetched once.
            quality: AudioQuality::High,
            agreed: Vec::new(),
        }
    }
}

/// The music sources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    /// The ids of the providers that are switched on. One that is off is
    /// not shown, asked who is signed in, or asked what it needs. Where
    /// none of these is a provider there is, as in a settings file from
    /// before there were several sources, the first provider is on.
    pub enabled: Vec<String>,
    /// The id of the provider the window is showing: whose home, search
    /// and library it is. Empty, or a provider that is off, means the
    /// first that is on.
    pub current: String,
    /// The folders a provider that plays from folders is to look in,
    /// by provider id. Paths as the user chose them.
    pub folders: BTreeMap<String, Vec<String>>,
    /// The id of the application a provider asks its service in the
    /// name of, by provider id, where the user registered one of their
    /// own.
    pub applications: BTreeMap<String, String>,
    /// What the user agreed to before switching a source on, by provider
    /// id: a digest of the words they were shown, never the words. A
    /// source whose words have another digest is off until they agree
    /// again.
    pub agreed: BTreeMap<String, String>,
}

/// Window and startup behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Start hidden in the tray.
    pub start_minimized: bool,
    /// Closing the window hides it to the tray instead of quitting.
    pub minimize_to_tray: bool,
    /// Start when the user logs in.
    pub launch_at_login: bool,
    /// Look for a newer version at start-up, where azmusic updates
    /// itself (the AppImage). Nothing is fetched without being asked.
    pub check_for_updates: bool,
    /// Draw the windows with the processor, with no graphics driver
    /// loaded: a good deal less memory, and more work for the processor
    /// while something moves. Read once, as azmusic starts.
    pub software_rendering: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            start_minimized: false,
            minimize_to_tray: true,
            launch_at_login: false,
            check_for_updates: true,
            software_rendering: false,
        }
    }
}

/// Where the accent colour comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentSource {
    /// The theme's own.
    #[default]
    Theme,
    /// The colour in [`Appearance::accent_color`].
    Custom,
    /// KDE Plasma's accent, read live from `kdeglobals`.
    Kde,
    /// The desktop's accent colour from the settings portal.
    Portal,
}

/// Text size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSize {
    /// A little smaller than the theme's own size.
    Small,
    /// The theme's own size.
    #[default]
    Medium,
    /// Larger than the theme's own size.
    Large,
}

/// How lyrics are shown while they float over a page instead of having
/// the page to themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloatingLyrics {
    /// Nothing floats: lyrics are read on their own page only.
    Off,
    /// The line being sung, alone.
    #[default]
    Line,
    /// The line being sung between the one before and the one after,
    /// moving on as the song does.
    Scroll,
}

/// Theme, accent and font size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// The id of the theme: `system` (the desktop's Qt colours), `portal`
    /// (the desktop portal's light or dark), a built-in theme such as
    /// `dark` or `nord`, or the file name of one in the themes folder.
    pub theme: String,
    /// Where the accent colour comes from.
    ///
    /// Written as `accent`. Files from before the settings page say
    /// `accent_source = "custom"` with the dark theme's grey, which nobody
    /// chose; that key is no longer read, so they get the theme's own.
    #[serde(rename = "accent")]
    pub accent_source: AccentSource,
    /// The accent when [`Self::accent_source`] is `custom`, as `#rrggbb`.
    pub accent_color: String,
    /// Text size.
    pub font_size: FontSize,
    /// How lyrics that float over a page are shown.
    pub floating_lyrics: FloatingLyrics,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "system".to_owned(),
            accent_source: AccentSource::Theme,
            accent_color: "#b0b0b0".to_owned(),
            font_size: FontSize::Medium,
            floating_lyrics: FloatingLyrics::Line,
        }
    }
}

/// Whether `text` is a colour as settings write one: `#rrggbb`.
fn is_color(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Volume, speed and quality.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    /// Volume, 0.0 to 1.0.
    pub volume: f32,
    /// Speed, 1.0 is normal.
    pub speed: f32,
    /// When the queue runs out, carry on with similar tracks from the
    /// service, where it offers them.
    pub autoplay: bool,
    /// Find streams as the signed-in account: the provider then hands the
    /// sign-in to its stream resolver. Off unless the user chose it.
    pub signed_in_streams: bool,
    /// How good a stream to ask for. A wish the provider follows as far
    /// as the service lets this listener.
    pub audio_quality: AudioQuality,
    /// Tell the service what is played while signed in, so the account's
    /// history and the service's suggestions follow, as they do when
    /// listening in its own player. On unless the user switched it off;
    /// while off, the service is asked nothing on this account.
    pub report_plays: bool,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            speed: 1.0,
            autoplay: true,
            signed_in_streams: false,
            audio_quality: AudioQuality::Normal,
            report_plays: true,
        }
    }
}

/// Discord Rich Presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Discord {
    /// Show the current track on Discord. Off until the user switches it
    /// on: what someone listens to is theirs to publish. A settings file
    /// that says `true` is taken at its word, whenever it was written.
    pub enabled: bool,
    /// Add a link to the song to the presence.
    pub show_buttons: bool,
    /// Stay connected but publish nothing.
    pub hide_listening: bool,
    /// What the Electron app called talking to arRPC (Vesktop, Discord in
    /// a browser) over its WebSocket ports. Nothing reads it: arRPC offers
    /// the same local socket Discord's own client does, and that is the
    /// one way azmusic talks to either. Kept so a file that has it still
    /// loads and an import still carries it, until the ports are done.
    pub use_arrpc: bool,
}

impl Default for Discord {
    fn default() -> Self {
        Self {
            enabled: false,
            show_buttons: true,
            hide_listening: false,
            use_arrpc: false,
        }
    }
}

/// Which plugins are switched on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plugins {
    /// Ids of enabled plugins.
    pub enabled: Vec<String>,
    /// What the user asked not to be offered again, by role: `lyrics`
    /// once the offer of the lyrics plugin was turned down for good. The
    /// plugin itself stays in the settings, to be switched on there.
    pub declined_offers: Vec<String>,
    /// What each enabled plugin asked to be allowed when the user switched
    /// it on, by id. A plugin that has come to ask for more waits to be
    /// switched on again.
    pub granted: std::collections::BTreeMap<String, Vec<String>>,
}

impl Settings {
    /// Parses settings from TOML. Unknown keys are ignored and missing keys
    /// take their defaults.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Serialises the settings as TOML.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// The same settings with any value the application cannot use put back
    /// to its default. A file edited by hand can hold anything.
    #[must_use]
    pub fn sanitised(mut self) -> Self {
        let defaults = PlaybackSettings::default();
        let playback = &mut self.playback;
        playback.volume = if playback.volume.is_finite() {
            playback.volume.clamp(0.0, 1.0)
        } else {
            defaults.volume
        };
        if !SPEED_RANGE.contains(&playback.speed) {
            playback.speed = defaults.speed;
        }
        let defaults = Appearance::default();
        let appearance = &mut self.appearance;
        appearance.theme = appearance.theme.trim().to_owned();
        if appearance.theme.is_empty() {
            appearance.theme = defaults.theme;
        }
        appearance.accent_color = appearance.accent_color.trim().to_ascii_lowercase();
        if !is_color(&appearance.accent_color) {
            appearance.accent_color = defaults.accent_color;
        }
        let sources = &mut self.sources;
        without_repeats(&mut sources.enabled);
        sources.current = sources.current.trim().to_owned();
        for folders in sources.folders.values_mut() {
            without_repeats(folders);
        }
        sources.folders.retain(|_, folders| !folders.is_empty());
        for id in sources.applications.values_mut() {
            *id = id.trim().to_owned();
        }
        sources.applications.retain(|_, id| is_application_id(id));
        sources.agreed.retain(|_, digest| is_stem(digest));
        without_repeats(&mut self.offline.agreed);
        self
    }
}

/// The longest id of an application kept. The ones services give out are
/// a few dozen characters.
const LONGEST_APPLICATION_ID: usize = 128;

/// Whether `id` can be the id of an application registered at a service.
/// It goes into addresses and request bodies, so it is letters, digits
/// and the few marks such ids are written with, and nothing else.
pub fn is_application_id(id: &str) -> bool {
    (1..=LONGEST_APPLICATION_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'='))
}

/// Trims every entry and keeps the first of each, in order, leaving out
/// the empty ones.
fn without_repeats(list: &mut Vec<String>) {
    let mut kept: Vec<String> = Vec::with_capacity(list.len());
    for entry in list.drain(..) {
        let entry = entry.trim().to_owned();
        if !entry.is_empty() && !kept.contains(&entry) {
            kept.push(entry);
        }
    }
    *list = kept;
}

/// The settings file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsFile {
    path: PathBuf,
}

impl SettingsFile {
    /// A settings file at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `azmusic/settings.toml` in the user's config directory: under
    /// `$XDG_CONFIG_HOME` when that is set to an absolute path, as the XDG
    /// specification asks, and otherwise under `~/.config`. `None` when
    /// neither can be worked out.
    pub fn in_user_config() -> Option<Self> {
        Self::in_config_dir(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
    }

    fn in_config_dir(xdg_config_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<Self> {
        let base = xdg_config_home
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                home.filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join(".config"))
            })?;
        Some(Self::at(base.join("azmusic").join("settings.toml")))
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the settings. A file that does not exist gives the defaults.
    ///
    /// So does one that cannot be read or understood, with a warning in the
    /// log; such a file is first copied to `settings.toml.unreadable`, so
    /// the next save does not destroy what the user wrote.
    pub fn load(&self) -> Settings {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Settings::default(),
            Err(error) => {
                tracing::warn!(path = %self.path.display(), %error, "could not read the settings; using the defaults");
                return Settings::default();
            }
        };
        match Settings::from_toml(&text) {
            Ok(settings) => settings.sanitised(),
            Err(error) => {
                let kept = self.path.with_extension("toml.unreadable");
                tracing::warn!(
                    path = %self.path.display(),
                    kept_as = %kept.display(),
                    %error,
                    "the settings file could not be understood; using the defaults"
                );
                if let Err(error) = std::fs::copy(&self.path, &kept) {
                    tracing::warn!(%error, "could not keep a copy of the settings file");
                }
                Settings::default()
            }
        }
    }

    /// Writes the settings, creating the directory if needed. The file is
    /// replaced in one step, so a crash part-way cannot leave half a file.
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        let text = settings.to_toml().map_err(io::Error::other)?;
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let partial = self.path.with_extension("toml.partial");
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, &self.path)
    }
}

/// Importing settings from the Electron app this project replaces.
pub mod legacy {
    use serde::Deserialize;

    use super::{AccentSource, FontSize, Settings};

    /// The result of importing an Electron `settings.json`.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Import {
        /// The settings that carried over.
        pub settings: Settings,
        /// Plain-language notes about what did not carry over, for showing to
        /// the user once after the import.
        pub notes: Vec<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Root {
        general: General,
        appearance: Appearance,
        discord: Discord,
        plugins: Plugins,
        advanced: Advanced,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct General {
        start_minimized: Option<bool>,
        minimize_to_tray: Option<bool>,
        launch_at_login: Option<bool>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Appearance {
        theme: Option<String>,
        accent_color: Option<String>,
        accent_source: Option<String>,
        font_size: Option<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Discord {
        enabled: Option<bool>,
        show_buttons: Option<bool>,
        hide_listening: Option<bool>,
        use_arrpc: Option<bool>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Plugins {
        enabled_plugins: Vec<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Advanced {
        custom_css: String,
        custom_js: String,
    }

    /// What became of each plugin the Electron app shipped.
    enum Successor {
        /// A first-party plugin with this id.
        Plugin(&'static str),
        /// Now part of the app itself.
        BuiltIn,
    }

    fn successor(legacy_name: &str) -> Option<Successor> {
        Some(match legacy_name {
            "Multi-Source Lyrics CC" | "Multi-Source Lyrics" => Successor::Plugin("lyrics-overlay"),
            "sleep-timer" => Successor::Plugin("sleep-timer"),
            "fine-volume-control" | "playback-speed" | "picture-in-picture" => Successor::BuiltIn,
            _ => return None,
        })
    }

    /// Converts the Electron app's `settings.json` into azmusic settings.
    ///
    /// Everything with an equivalent is kept. Custom CSS, custom JavaScript
    /// and third-party page plugins have no equivalent in a native app; they
    /// are listed in [`Import::notes`] rather than silently dropped.
    ///
    /// The audio quality is not among what is read: the Electron app kept
    /// none. It showed the service's web app, whose own quality setting
    /// lived in the page, out of reach of `settings.json`.
    pub fn import_electron(json: &str) -> Result<Import, serde_json::Error> {
        let old: Root = serde_json::from_str(json)?;
        let mut settings = Settings::default();
        let mut notes = Vec::new();

        let g = &mut settings.general;
        g.start_minimized = old.general.start_minimized.unwrap_or(g.start_minimized);
        g.minimize_to_tray = old.general.minimize_to_tray.unwrap_or(g.minimize_to_tray);
        g.launch_at_login = old.general.launch_at_login.unwrap_or(g.launch_at_login);

        let a = &mut settings.appearance;
        let old_theme_was_system = old.appearance.theme.as_deref() == Some("system");
        if let Some(theme) = old
            .appearance
            .theme
            .filter(|t| ["system", "light", "dark"].contains(&t.as_str()))
        {
            a.theme = theme;
        }
        // The old app always had a custom accent unless it followed KDE.
        if let Some(color) = old.appearance.accent_color.map(|c| c.trim().to_owned())
            && !color.is_empty()
        {
            a.accent_color = color;
            a.accent_source = AccentSource::Custom;
        }
        if old.appearance.accent_source.as_deref() == Some("kde") {
            a.accent_source = AccentSource::Kde;
        }
        // Its "system" theme followed the desktop's light or dark, which is
        // the Portal theme here.
        if a.theme == "system" && old_theme_was_system {
            a.theme = "portal".to_owned();
        }
        a.font_size = match old.appearance.font_size.as_deref() {
            Some("small") => FontSize::Small,
            Some("large") => FontSize::Large,
            _ => FontSize::Medium,
        };

        let d = &mut settings.discord;
        // Kept as it was there, and there it was on unless switched off.
        d.enabled = old.discord.enabled.unwrap_or(true);
        d.show_buttons = old.discord.show_buttons.unwrap_or(d.show_buttons);
        d.hide_listening = old.discord.hide_listening.unwrap_or(d.hide_listening);
        d.use_arrpc = old.discord.use_arrpc.unwrap_or(d.use_arrpc);

        for name in &old.plugins.enabled_plugins {
            match successor(name) {
                Some(Successor::Plugin(id)) => {
                    if !settings.plugins.enabled.iter().any(|e| e == id) {
                        settings.plugins.enabled.push(id.to_owned());
                    }
                }
                Some(Successor::BuiltIn) => {}
                None => notes.push(format!(
                    "The plugin \"{name}\" was written for the old web-based app and cannot run \
                     here. Check whether a new version exists."
                )),
            }
        }

        if !old.advanced.custom_css.trim().is_empty() {
            notes.push(
                "Your custom CSS was not imported: there is no web page to style any more. \
                 A theme file can change colours, fonts and spacing instead."
                    .to_owned(),
            );
        }
        if !old.advanced.custom_js.trim().is_empty() {
            notes.push(
                "Your custom JavaScript was not imported: there is no web page to run it in. \
                 A plugin can do the same job."
                    .to_owned(),
            );
        }

        Ok(Import { settings, notes })
    }
}

#[cfg(test)]
mod tests {
    use super::legacy::import_electron;
    use super::*;

    #[test]
    fn defaults_match_the_electron_app() {
        let s = Settings::default();
        assert!(!s.general.start_minimized);
        assert!(s.general.minimize_to_tray);
        assert!(!s.general.software_rendering);
        assert_eq!(s.appearance.theme, "system");
        assert_eq!(s.appearance.accent_color, "#b0b0b0");
        assert!(s.discord.show_buttons && !s.discord.use_arrpc);
    }

    #[test]
    fn plays_are_told_unless_switched_off_and_a_file_keeps_what_it_says() {
        // As the service's own player does.
        assert!(Settings::default().playback.report_plays);
        let s = Settings::from_toml("[playback]\nvolume = 0.5\n").expect("parses");
        assert!(
            s.playback.report_plays,
            "a file from before the setting gets the default"
        );
        let s = Settings::from_toml("[playback]\nreport_plays = false\n").expect("parses");
        assert!(!s.playback.report_plays);
        let again = Settings::from_toml(&s.to_toml().expect("serialises")).expect("parses");
        assert!(!again.playback.report_plays);
    }

    #[test]
    fn discord_is_off_until_switched_on_and_a_file_keeps_what_it_says() {
        // Unlike the Electron app, on purpose.
        assert!(!Settings::default().discord.enabled);
        let s = Settings::from_toml("[appearance]\ntheme = \"dark\"\n").expect("parses");
        assert!(
            !s.discord.enabled,
            "a file that says nothing gets the default"
        );
        // Every file azmusic wrote before the default changed says this.
        let old = "[discord]\nenabled = true\nshow_buttons = true\nhide_listening = false\nuse_arrpc = true\n";
        let s = Settings::from_toml(old).expect("parses");
        assert!(s.discord.enabled && s.discord.use_arrpc);
    }

    #[test]
    fn the_accent_is_the_themes_own_unless_one_was_chosen() {
        // What every file written before the settings page says.
        let old = "[appearance]\naccent_source = \"custom\"\naccent_color = \"#b0b0b0\"\n";
        let s = Settings::from_toml(old).expect("parses");
        assert_eq!(s.appearance.accent_source, AccentSource::Theme);

        let chosen = "[appearance]\naccent = \"custom\"\naccent_color = \"#FF3366\"\n";
        let s = Settings::from_toml(chosen).expect("parses").sanitised();
        assert_eq!(s.appearance.accent_source, AccentSource::Custom);
        assert_eq!(s.appearance.accent_color, "#ff3366");
        let text = s.to_toml().expect("serialises");
        assert!(text.contains("accent = \"custom\""), "{text}");
        assert!(!text.contains("accent_source"), "{text}");
    }

    #[test]
    fn appearance_settings_nothing_can_use_go_back_to_the_defaults() {
        let mut s = Settings::default();
        s.appearance.theme = "   ".to_owned();
        s.appearance.accent_color = "red".to_owned();
        let s = s.sanitised();
        assert_eq!(s.appearance.theme, "system");
        assert_eq!(s.appearance.accent_color, "#b0b0b0");
        // A theme that is not installed is kept: it may be installed later.
        let mut s = Settings::default();
        s.appearance.theme = "plum.toml".to_owned();
        assert_eq!(s.sanitised().appearance.theme, "plum.toml");
    }

    #[test]
    fn a_file_from_before_offers_could_be_declined_declines_none() {
        let s = Settings::from_toml("[plugins]\nenabled = [\"sleep-timer\"]\n").expect("parses");
        assert_eq!(s.plugins.enabled, ["sleep-timer"]);
        assert!(s.plugins.declined_offers.is_empty());
    }

    #[test]
    fn the_audio_quality_is_normal_until_chosen_and_is_kept_by_name() {
        let s = Settings::from_toml("[playback]\nvolume = 0.5\n").expect("parses");
        assert_eq!(s.playback.audio_quality, AudioQuality::Normal);
        let mut s = Settings::default();
        s.playback.audio_quality = AudioQuality::High;
        let text = s.to_toml().expect("serialises");
        assert!(text.contains("audio_quality = \"high\""), "{text}");
        assert_eq!(Settings::from_toml(&text).expect("parses"), s);
        let low = Settings::from_toml("[playback]\naudio_quality = \"low\"\n").expect("parses");
        assert_eq!(low.playback.audio_quality, AudioQuality::Low);
    }

    #[test]
    fn songs_are_saved_at_the_best_quality_until_another_is_chosen() {
        // A file from before songs could be saved says nothing of it.
        let s = Settings::from_toml("[playback]\naudio_quality = \"low\"\n").expect("parses");
        assert_eq!(s.offline.quality, AudioQuality::High);
        assert!(s.offline.agreed.is_empty());
        // And the quality to save at is not the one to stream at.
        assert_eq!(s.playback.audio_quality, AudioQuality::Low);

        let mut s = Settings::default();
        s.offline.quality = AudioQuality::Normal;
        s.offline.agreed = vec!["ytmusic".into()];
        let text = s.to_toml().expect("serialises");
        assert!(text.contains("[offline]"), "{text}");
        assert!(text.contains("quality = \"normal\""), "{text}");
        assert_eq!(Settings::from_toml(&text).expect("parses"), s);

        // A list edited by hand is tidied as the others are.
        let text = "[offline]\nagreed = [\" ytmusic \", \"ytmusic\", \"\", \"other\"]\n";
        let s = Settings::from_toml(text).expect("parses").sanitised();
        assert_eq!(s.offline.agreed, ["ytmusic", "other"]);
        assert_eq!(s.offline.quality, AudioQuality::High);
    }

    #[test]
    fn a_partial_file_keeps_defaults_for_the_rest() {
        let s = Settings::from_toml("[appearance]\ntheme = \"dark\"\n").expect("parses");
        assert_eq!(s.appearance.theme, "dark");
        assert_eq!(s.appearance.font_size, FontSize::Medium);
        assert_eq!(s.appearance.floating_lyrics, FloatingLyrics::Line);
        assert!(s.general.minimize_to_tray);
    }

    #[test]
    fn drawing_without_the_graphics_card_is_off_unless_the_file_says_so() {
        let before = Settings::from_toml("[general]\nstart_minimized = true\n").expect("parses");
        assert!(!before.general.software_rendering);
        let chosen = Settings::from_toml("[general]\nsoftware_rendering = true\n").expect("parses");
        assert!(chosen.general.software_rendering);
        // The rest of the section keeps its defaults.
        assert!(chosen.general.minimize_to_tray);
    }

    #[test]
    fn a_file_from_before_there_were_sources_names_none() {
        let s = Settings::from_toml("[general]\nstart_minimized = true\n").expect("parses");
        assert!(s.sources.enabled.is_empty());
        assert_eq!(s.sources.current, "");
        assert!(s.sources.folders.is_empty());
        assert!(s.sources.applications.is_empty());
        assert!(s.sources.agreed.is_empty());
    }

    #[test]
    fn what_was_agreed_to_is_kept_as_a_digest_and_as_nothing_else() {
        let digest = "0123456789abcdef0123456789abcdef";
        let text =
            format!("[sources.agreed]\none = \"{digest}\"\ntwo = \"I agree\"\nthree = \"\"\n");
        let s = Settings::from_toml(&text).expect("parses").sanitised();
        assert_eq!(s.sources.agreed.len(), 1);
        assert_eq!(s.sources.agreed["one"], digest);
        let again = Settings::from_toml(&s.to_toml().expect("writes")).expect("parses");
        assert_eq!(again, s);
    }

    #[test]
    fn the_id_of_an_application_is_kept_and_nothing_else_in_its_place() {
        let text = "[sources.applications]\nother = \" aB3-x_y.z~4= \"\nblank = \" \"\n\
                    odd = \"one two\"\naddress = \"https://example.org/?a=b\"\n";
        let s = Settings::from_toml(text).expect("parses").sanitised();
        assert_eq!(s.sources.applications.len(), 1);
        assert_eq!(s.sources.applications["other"], "aB3-x_y.z~4=");
        let again = Settings::from_toml(&s.to_toml().expect("writes")).expect("parses");
        assert_eq!(again, s);
        assert!(!is_application_id(&"a".repeat(129)));
    }

    #[test]
    fn sources_are_tidied() {
        let text = "[sources]\nenabled = [\" local \", \"ytmusic\", \"local\", \"\"]\n\
                    current = \" local \"\n\
                    [sources.folders]\nlocal = [\"/music\", \"/music\"]\nother = [\" \"]\n";
        let s = Settings::from_toml(text).expect("parses").sanitised();
        assert_eq!(s.sources.enabled, ["local", "ytmusic"]);
        assert_eq!(s.sources.current, "local");
        assert_eq!(s.sources.folders.len(), 1);
        assert_eq!(s.sources.folders["local"], ["/music"]);
        // And they are written back as they were read.
        let again = Settings::from_toml(&s.to_toml().expect("writes")).expect("parses");
        assert_eq!(again, s);
    }

    #[test]
    fn how_lyrics_float_is_kept() {
        for (written, how) in [
            ("off", FloatingLyrics::Off),
            ("line", FloatingLyrics::Line),
            ("scroll", FloatingLyrics::Scroll),
        ] {
            let text = format!("[appearance]\nfloating_lyrics = \"{written}\"\n");
            let s = Settings::from_toml(&text).expect("parses");
            assert_eq!(s.appearance.floating_lyrics, how);
            let again = Settings::from_toml(&s.to_toml().expect("writes")).expect("parses");
            assert_eq!(again.appearance.floating_lyrics, how);
        }
    }

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings::default();
        s.appearance.accent_source = AccentSource::Kde;
        s.plugins.enabled = vec!["lyrics-overlay".into()];
        s.plugins.declined_offers = vec!["lyrics".into()];
        s.plugins
            .granted
            .insert("lyrics-overlay".into(), vec!["player".into()]);
        s.playback.speed = 1.25;
        let text = s.to_toml().expect("serialises");
        assert_eq!(Settings::from_toml(&text).expect("parses"), s);
    }

    /// A directory under the system's temporary one, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("azmusic-settings-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_file_gives_the_defaults_and_saving_creates_it() {
        let scratch = Scratch::new("missing");
        let file = SettingsFile::at(scratch.0.join("azmusic").join("settings.toml"));
        assert_eq!(file.load(), Settings::default());

        let mut settings = Settings::default();
        settings.playback.volume = 0.4;
        settings.playback.autoplay = false;
        settings.general.start_minimized = true;
        file.save(&settings).expect("saves");
        assert_eq!(file.load(), settings);
        // Nothing is left behind from writing it in one step.
        let names: Vec<_> = std::fs::read_dir(file.path().parent().expect("has a parent"))
            .expect("lists")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["settings.toml"]);
    }

    #[test]
    fn a_file_that_cannot_be_understood_is_kept_aside() {
        let scratch = Scratch::new("broken");
        std::fs::create_dir_all(&scratch.0).expect("creates");
        let file = SettingsFile::at(scratch.0.join("settings.toml"));
        std::fs::write(file.path(), "[playback\nvolume = loud").expect("writes");

        assert_eq!(file.load(), Settings::default());
        let kept = std::fs::read_to_string(scratch.0.join("settings.toml.unreadable"));
        assert_eq!(kept.expect("kept a copy"), "[playback\nvolume = loud");
    }

    #[test]
    fn values_the_app_cannot_use_go_back_to_defaults() {
        let text = "[playback]\nvolume = 7.5\nspeed = 0.0\n";
        let settings = Settings::from_toml(text).expect("parses").sanitised();
        assert_eq!(settings.playback.volume, 1.0);
        assert_eq!(settings.playback.speed, 1.0);

        let mut odd = Settings::default();
        odd.playback.volume = f32::NAN;
        odd.playback.speed = 2.0;
        let odd = odd.sanitised();
        assert_eq!(odd.playback.volume, 1.0);
        assert_eq!(odd.playback.speed, 2.0);
    }

    #[test]
    fn the_file_lives_in_the_xdg_config_directory() {
        let path = |xdg: Option<&str>, home: Option<&str>| {
            SettingsFile::in_config_dir(xdg.map(PathBuf::from), home.map(PathBuf::from))
                .map(|file| file.path().to_owned())
        };
        assert_eq!(
            path(Some("/custom"), Some("/home/someone")),
            Some(PathBuf::from("/custom/azmusic/settings.toml"))
        );
        assert_eq!(
            path(None, Some("/home/someone")),
            Some(PathBuf::from("/home/someone/.config/azmusic/settings.toml"))
        );
        // A relative XDG_CONFIG_HOME is to be ignored, says the specification.
        assert_eq!(
            path(Some("relative"), Some("/home/someone")),
            Some(PathBuf::from("/home/someone/.config/azmusic/settings.toml"))
        );
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn imports_an_electron_settings_file() {
        let json = r##"{
            "general": { "start_minimized": true, "minimize_to_tray": false },
            "appearance": { "theme": "dark", "accent_color": " #ff3366 ", "accent_source": "kde", "font_size": "large" },
            "discord": { "enabled": false, "use_arrpc": true },
            "plugins": { "enabled_plugins": ["fine-volume-control", "Multi-Source Lyrics CC", "sleep-timer", "my-own-plugin"] },
            "advanced": { "custom_css": "body { color: red }", "custom_js": "" }
        }"##;
        let import = import_electron(json).expect("valid json");
        let s = import.settings;
        assert!(s.general.start_minimized);
        assert!(!s.general.minimize_to_tray);
        assert!(
            !s.general.launch_at_login,
            "missing keys keep their defaults"
        );
        assert_eq!(s.appearance.theme, "dark");
        assert_eq!(s.appearance.accent_color, "#ff3366");
        assert_eq!(s.appearance.accent_source, AccentSource::Kde);
        assert_eq!(s.appearance.font_size, FontSize::Large);
        assert!(!s.discord.enabled);
        assert!(s.discord.use_arrpc);
        assert!(s.discord.show_buttons);
        assert_eq!(s.plugins.enabled, ["lyrics-overlay", "sleep-timer"]);
        assert_eq!(
            import.notes.len(),
            2,
            "one note for the unknown plugin, one for the CSS"
        );
    }

    #[test]
    fn an_empty_electron_file_gives_the_electron_apps_defaults() {
        let import = import_electron("{}").expect("valid json");
        // The one default that differs: the old app showed the song on
        // Discord unless told not to, and an import keeps what was so.
        let mut expected = Settings::default();
        expected.discord.enabled = true;
        assert_eq!(import.settings, expected);
        assert!(import.notes.is_empty());
        // Whatever such a file says about the audio, none of it is a
        // quality the old app knew: the default stays.
        let odd =
            import_electron(r#"{ "playback": { "audio_quality": "high" } }"#).expect("valid json");
        assert_eq!(odd.settings.playback.audio_quality, AudioQuality::Normal);

        let on = import_electron(r#"{ "discord": { "enabled": true, "show_buttons": false } }"#)
            .expect("valid json");
        assert!(on.settings.discord.enabled && !on.settings.discord.show_buttons);
        let off = import_electron(r#"{ "discord": { "enabled": false } }"#).expect("valid json");
        assert!(!off.settings.discord.enabled);
    }
}
