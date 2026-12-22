// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! User settings.
//!
//! Stored as TOML in the user's config directory. Every field has a default,
//! so a missing or partial file loads cleanly and new settings can be added
//! without a migration.

use serde::{Deserialize, Serialize};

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
}

impl Default for General {
    fn default() -> Self {
        Self {
            start_minimized: false,
            minimize_to_tray: true,
            launch_at_login: false,
        }
    }
}

/// Where the accent colour comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentSource {
    /// The colour in [`Appearance::accent_color`].
    #[default]
    Custom,
    /// KDE Plasma's accent, read live from `kdeglobals`.
    Kde,
    /// The desktop's accent colour from the settings portal.
    System,
}

/// Text size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSize {
    /// 13 px base.
    Small,
    /// 14 px base.
    #[default]
    Medium,
    /// 16 px base.
    Large,
}

impl FontSize {
    /// The base font size in pixels.
    pub fn px(self) -> u32 {
        match self {
            Self::Small => 13,
            Self::Medium => 14,
            Self::Large => 16,
        }
    }
}

/// Theme, accent and font size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// `system`, `light`, `dark`, or the name of an installed theme.
    pub theme: String,
    /// Where the accent colour comes from.
    pub accent_source: AccentSource,
    /// The custom accent, and the fallback when the chosen source has none.
    pub accent_color: String,
    /// Text size.
    pub font_size: FontSize,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "system".to_owned(),
            accent_source: AccentSource::Custom,
            accent_color: "#b0b0b0".to_owned(),
            font_size: FontSize::Medium,
        }
    }
}

/// Volume, speed and quality.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    /// Volume, 0.0 to 1.0.
    pub volume: f32,
    /// Speed, 1.0 is normal.
    pub speed: f32,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            speed: 1.0,
        }
    }
}

/// Discord Rich Presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Discord {
    /// Show the current track on Discord.
    pub enabled: bool,
    /// Add link buttons to the presence.
    pub show_buttons: bool,
    /// Stay connected but publish nothing.
    pub hide_listening: bool,
    /// Talk to arRPC (Vesktop, Discord in a browser) instead of the Discord
    /// desktop client.
    pub use_arrpc: bool,
}

impl Default for Discord {
    fn default() -> Self {
        Self {
            enabled: true,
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
    pub fn import_electron(json: &str) -> Result<Import, serde_json::Error> {
        let old: Root = serde_json::from_str(json)?;
        let mut settings = Settings::default();
        let mut notes = Vec::new();

        let g = &mut settings.general;
        g.start_minimized = old.general.start_minimized.unwrap_or(g.start_minimized);
        g.minimize_to_tray = old.general.minimize_to_tray.unwrap_or(g.minimize_to_tray);
        g.launch_at_login = old.general.launch_at_login.unwrap_or(g.launch_at_login);

        let a = &mut settings.appearance;
        if let Some(theme) = old
            .appearance
            .theme
            .filter(|t| ["system", "light", "dark"].contains(&t.as_str()))
        {
            a.theme = theme;
        }
        if let Some(color) = old.appearance.accent_color.map(|c| c.trim().to_owned())
            && !color.is_empty()
        {
            a.accent_color = color;
        }
        if old.appearance.accent_source.as_deref() == Some("kde") {
            a.accent_source = AccentSource::Kde;
        }
        a.font_size = match old.appearance.font_size.as_deref() {
            Some("small") => FontSize::Small,
            Some("large") => FontSize::Large,
            _ => FontSize::Medium,
        };

        let d = &mut settings.discord;
        d.enabled = old.discord.enabled.unwrap_or(d.enabled);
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
        assert_eq!(s.appearance.theme, "system");
        assert_eq!(s.appearance.accent_color, "#b0b0b0");
        assert!(s.discord.enabled && s.discord.show_buttons && !s.discord.use_arrpc);
    }

    #[test]
    fn a_partial_file_keeps_defaults_for_the_rest() {
        let s = Settings::from_toml("[appearance]\ntheme = \"dark\"\n").expect("parses");
        assert_eq!(s.appearance.theme, "dark");
        assert_eq!(s.appearance.font_size, FontSize::Medium);
        assert!(s.general.minimize_to_tray);
    }

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings::default();
        s.appearance.accent_source = AccentSource::Kde;
        s.plugins.enabled = vec!["lyrics-overlay".into()];
        s.playback.speed = 1.25;
        let text = s.to_toml().expect("serialises");
        assert_eq!(Settings::from_toml(&text).expect("parses"), s);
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
    fn an_empty_electron_file_gives_defaults() {
        let import = import_electron("{}").expect("valid json");
        assert_eq!(import.settings, Settings::default());
        assert!(import.notes.is_empty());
    }
}
