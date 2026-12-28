// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `plugin.toml`, the file that describes a plugin.

use serde::{Deserialize, Serialize};

/// A manifest could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    /// Not valid TOML, a missing required key, or an unknown key.
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    /// The id is not a lowercase slug.
    #[error(
        "plugin id {0:?} is invalid: use lowercase letters, digits and '-', 3 to 64 characters"
    )]
    InvalidId(String),
    /// A `network` entry is not a bare host name.
    #[error("network entry {0:?} is invalid: list bare host names such as \"lrclib.net\"")]
    InvalidHost(String),
    /// The plugin was built for an API version this app does not provide.
    #[error("plugin needs API {wanted}, this app provides {provided}")]
    IncompatibleApi {
        /// The version the plugin asked for.
        wanted: String,
        /// The version this build provides.
        provided: String,
    },
}

/// What a plugin is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    /// Runs in the background and may contribute interface elements.
    Background,
    /// Adds a music service.
    Provider,
}

/// What a plugin is allowed to use. Everything defaults to "nothing".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// Hosts the plugin may send HTTPS requests to.
    pub network: Vec<String>,
    /// May read what is playing.
    pub player: bool,
    /// May control playback: play, pause, skip, seek, volume, speed.
    pub player_control: bool,
    /// May read the lyrics the music service has for the track that is
    /// loaded.
    pub service_lyrics: bool,
}

/// The contents of `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Unique id, a lowercase slug. Also the plugin's folder name.
    pub id: String,
    /// Name shown in Settings.
    pub name: String,
    /// The plugin's own version.
    pub version: String,
    /// One line shown under the name.
    #[serde(default)]
    pub description: String,
    /// What the plugin is.
    pub kind: PluginKind,
    /// The plugin API version it was built against, as `major.minor`.
    pub api: String,
    /// The component file, relative to the manifest.
    #[serde(default = "default_component")]
    pub component: String,
    /// What the plugin stands in for: `lyrics` for the one the lyrics
    /// come from, `sleep-timer` for one that pauses the music after a
    /// while. While it runs, what it shows is where the user looks for
    /// that; and one that ships with azmusic and is off is offered there,
    /// where azmusic has an offer for the role.
    #[serde(default)]
    pub provides: Vec<String>,
    /// What the plugin may use.
    #[serde(default)]
    pub permissions: Permissions,
}

fn default_component() -> String {
    "plugin.wasm".to_owned()
}

impl Manifest {
    /// Parses and validates a manifest against this build's API version.
    pub fn from_toml(text: &str) -> Result<Self, ManifestError> {
        Self::from_toml_for_api(text, azmusic_plugin_api::API_VERSION)
    }

    /// Parses and validates a manifest against a given host API version.
    pub fn from_toml_for_api(text: &str, host_api: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text)?;

        let id_ok = (3..=64).contains(&manifest.id.len())
            && manifest
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !manifest.id.starts_with('-')
            && !manifest.id.ends_with('-');
        if !id_ok {
            return Err(ManifestError::InvalidId(manifest.id));
        }

        for host in &manifest.permissions.network {
            let host_ok = !host.is_empty()
                && host.contains('.')
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                && !host.starts_with('.')
                && !host.ends_with('.');
            if !host_ok {
                return Err(ManifestError::InvalidHost(host.clone()));
            }
        }

        if !api_compatible(&manifest.api, host_api) {
            return Err(ManifestError::IncompatibleApi {
                wanted: manifest.api,
                provided: host_api.to_owned(),
            });
        }
        Ok(manifest)
    }
}

/// Semver compatibility for a `major.minor` request against a host version.
///
/// From 1.0 on, the major must match and the host's minor must be at least
/// the plugin's. Before 1.0 every minor may break, so major and minor must
/// both match exactly.
fn api_compatible(wanted: &str, host: &str) -> bool {
    fn parts(v: &str) -> Option<(u32, u32)> {
        let mut it = v.split('.');
        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
    }
    match (parts(wanted), parts(host)) {
        (Some((0, want_minor)), Some((0, host_minor))) => want_minor == host_minor,
        (Some((want_major, want_minor)), Some((host_major, host_minor))) => {
            want_major == host_major && want_minor <= host_minor
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LYRICS: &str = r#"
id = "lyrics-overlay"
name = "Lyrics Overlay"
version = "1.0.0"
description = "Synced lyrics from LRCLIB and NetEase."
kind = "background"
api = "0.1"
provides = ["lyrics"]

[permissions]
network = ["lrclib.net"]
player = true
"#;

    #[test]
    fn reads_a_full_manifest() {
        let m = Manifest::from_toml(LYRICS).expect("valid manifest");
        assert_eq!(m.id, "lyrics-overlay");
        assert_eq!(m.kind, PluginKind::Background);
        assert_eq!(m.component, "plugin.wasm");
        assert_eq!(m.permissions.network, ["lrclib.net"]);
        assert!(m.permissions.player && !m.permissions.player_control);
        assert!(!m.permissions.service_lyrics);
        assert_eq!(m.provides, ["lyrics"]);
        let asking = LYRICS.replace("player = true", "player = true\nservice_lyrics = true");
        let m = Manifest::from_toml(&asking).expect("valid manifest");
        assert!(m.permissions.service_lyrics);
    }

    #[test]
    fn the_plugins_that_ship_say_what_they_provide() {
        let shipped = |folder: &str| {
            let path = format!(
                "{}/../../plugins/{folder}/plugin.toml",
                env!("CARGO_MANIFEST_DIR")
            );
            let text = std::fs::read_to_string(&path).expect("the manifest is in the repository");
            Manifest::from_toml(&text).expect("valid manifest")
        };
        // The offer where the lyrics would be finds its plugin by this.
        assert_eq!(shipped("lyrics-overlay").provides, ["lyrics"]);
        // And the player bar's menu the panel it opens by this.
        assert_eq!(shipped("sleep-timer").provides, ["sleep-timer"]);
        assert!(shipped("example").provides.is_empty());
    }

    #[test]
    fn permissions_default_to_nothing() {
        let m = Manifest::from_toml(
            "id = \"tiny\"\nname = \"Tiny\"\nversion = \"0.1.0\"\nkind = \"background\"\napi = \"0.1\"\n",
        )
        .expect("valid manifest");
        assert_eq!(m.permissions, Permissions::default());
        assert!(m.provides.is_empty());
    }

    #[test]
    fn rejects_bad_ids_hosts_and_unknown_keys() {
        let with = |from: &str, to: &str| LYRICS.replace(from, to);
        assert!(matches!(
            Manifest::from_toml(&with("lyrics-overlay", "Lyrics Overlay")),
            Err(ManifestError::InvalidId(_))
        ));
        assert!(matches!(
            Manifest::from_toml(&with("lrclib.net", "https://lrclib.net/api")),
            Err(ManifestError::InvalidHost(_))
        ));
        assert!(matches!(
            Manifest::from_toml(&with("player = true", "filesystem = true")),
            Err(ManifestError::Parse(_))
        ));
    }

    #[test]
    fn api_versions_follow_semver() {
        assert!(api_compatible("0.1", "0.1.0"));
        assert!(!api_compatible("0.1", "0.2.0"), "0.x minors may break");
        assert!(api_compatible("1.2", "1.4.0"));
        assert!(
            !api_compatible("1.5", "1.4.0"),
            "plugin is newer than the host"
        );
        assert!(!api_compatible("2.0", "1.4.0"));
        assert!(!api_compatible("nonsense", "1.0.0"));
        assert!(matches!(
            Manifest::from_toml_for_api(LYRICS, "0.2.0"),
            Err(ManifestError::IncompatibleApi { .. })
        ));
    }
}
