// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding plugins on disk.
//!
//! A plugin is a folder that holds a `plugin.toml` and the component it
//! names. Nothing of a plugin runs here: this only reads manifests.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::manifest::{Manifest, Permissions, PluginKind};

/// Where the host looks for plugins and keeps what they store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginDirs {
    /// Folders of plugins that ship with azmusic, looked through in order.
    /// Nothing is written to them.
    pub bundled: Vec<PathBuf>,
    /// The folder the user installs plugins into.
    pub user: PathBuf,
    /// Where each plugin's own storage is kept, in a folder named after it.
    pub state: PathBuf,
}

/// A plugin folder, whether or not it can be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    /// The manifest's id, or the folder's name when the manifest could not
    /// be read.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) description: String,
    pub(crate) first_party: bool,
    /// What the manifest says the plugin stands in for (`provides`).
    pub(crate) provides: Vec<String>,
    pub(crate) permissions: Permissions,
    /// The component to run. `Err` says, in words for the user, why this
    /// plugin cannot be run at all.
    pub(crate) component: Result<PathBuf, String>,
}

impl Found {
    /// What the plugin asks to be allowed, as the keys the core keeps with
    /// the user's agreement: `player`, `player_control`, `service_lyrics`,
    /// `network:<host>`.
    pub(crate) fn permission_keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        if self.permissions.player {
            keys.push("player".to_owned());
        }
        if self.permissions.player_control {
            keys.push("player_control".to_owned());
        }
        if self.permissions.service_lyrics {
            keys.push("service_lyrics".to_owned());
        }
        for host in &self.permissions.network {
            let key = format!("network:{}", host.to_ascii_lowercase());
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }
}

/// Looks through every directory. Bundled plugins come first, in the order
/// of their directories, then the user's; within a directory they are in
/// order of id.
///
/// When two folders give the same id the first one found is kept, so a
/// plugin the user installed never stands in for one that ships with
/// azmusic: the first-party mark is a statement of where the code came
/// from.
pub(crate) fn scan(dirs: &PluginDirs) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let mut seen = BTreeSet::new();
    let places = dirs
        .bundled
        .iter()
        .map(|dir| (dir, true))
        .chain(std::iter::once((&dirs.user, false)));
    for (dir, first_party) in places {
        for folder in plugin_folders(dir) {
            let plugin = read_folder(&folder, first_party);
            if seen.insert(plugin.id.clone()) {
                found.push(plugin);
            } else {
                tracing::warn!(
                    plugin = %plugin.id,
                    folder = %folder.display(),
                    "ignoring a plugin whose id another plugin already has"
                );
            }
        }
    }
    found
}

/// The folders in `dir` that hold a `plugin.toml`, in order of name. A
/// directory that is not there holds none.
fn plugin_folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("plugin.toml").is_file())
        .collect();
    folders.sort();
    folders
}

fn read_folder(folder: &Path, first_party: bool) -> Found {
    let folder_name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let unreadable = |why: String| Found {
        id: folder_name.clone(),
        name: folder_name.clone(),
        version: String::new(),
        description: String::new(),
        first_party,
        provides: Vec::new(),
        permissions: Permissions::default(),
        component: Err(why),
    };

    let text = match std::fs::read_to_string(folder.join("plugin.toml")) {
        Ok(text) => text,
        Err(error) => return unreadable(format!("Its plugin.toml could not be read: {error}.")),
    };
    let manifest = match Manifest::from_toml(&text) {
        Ok(manifest) => manifest,
        Err(error) => {
            // A TOML error runs over several lines; the first says what.
            let error = error.to_string();
            let line = error.lines().next().unwrap_or_default().trim();
            return unreadable(format!("Its plugin.toml is not valid: {line}."));
        }
    };

    let component = if manifest.id != folder_name {
        Err(format!(
            "Its folder is named \"{folder_name}\" but its id is \"{}\"; the two must be the same.",
            manifest.id
        ))
    } else if manifest.kind == PluginKind::Provider {
        Err("Plugins that add a music service are not supported yet.".to_owned())
    } else if !is_plain_file_name(&manifest.component) {
        Err(format!(
            "Its component \"{}\" must be a file in the plugin's own folder.",
            manifest.component
        ))
    } else {
        let path = folder.join(&manifest.component);
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!("Its file {} is missing.", manifest.component))
        }
    };

    // Two folders can only claim one id when one of them is misnamed; that
    // one is listed under its folder's name so both can be told apart.
    let id = if manifest.id == folder_name {
        manifest.id
    } else {
        folder_name
    };
    Found {
        id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        first_party,
        provides: manifest.provides,
        permissions: manifest.permissions,
        component,
    }
}

/// Whether `name` names a file directly in a folder: no path separators and
/// no way up out of it.
fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && Path::new(name).file_name().is_some_and(|file| file == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;

    const MANIFEST: &str = "id = \"ID\"\nname = \"A plugin\"\nversion = \"1.2.3\"\nkind = \"background\"\napi = \"0.1\"\n";

    fn put(dir: &Path, folder: &str, manifest: &str, component: Option<&str>) {
        let folder = dir.join(folder);
        std::fs::create_dir_all(&folder).expect("the folder is made");
        std::fs::write(folder.join("plugin.toml"), manifest).expect("the manifest is written");
        if let Some(component) = component {
            std::fs::write(folder.join(component), b"not a component").expect("written");
        }
    }

    #[test]
    fn lists_bundled_plugins_first_and_keeps_the_first_of_an_id() {
        let scratch = Scratch::new();
        let dirs = scratch.dirs();
        let manifest = |id: &str| MANIFEST.replace("ID", id);
        put(&dirs.user, "aaa", &manifest("aaa"), Some("plugin.wasm"));
        put(&dirs.user, "timer", &manifest("timer"), Some("plugin.wasm"));
        put(
            &dirs.bundled[0],
            "timer",
            &manifest("timer"),
            Some("plugin.wasm"),
        );
        put(
            &dirs.bundled[0],
            "lyrics",
            &manifest("lyrics"),
            Some("plugin.wasm"),
        );

        let found = scan(&dirs);
        let ids: Vec<_> = found
            .iter()
            .map(|p| (p.id.as_str(), p.first_party))
            .collect();
        assert_eq!(ids, [("lyrics", true), ("timer", true), ("aaa", false)]);
        assert!(found.iter().all(|plugin| plugin.component.is_ok()));
        assert_eq!(found[0].version, "1.2.3");
    }

    #[test]
    fn carries_what_a_manifest_says_the_plugin_provides() {
        let scratch = Scratch::new();
        let dirs = scratch.dirs();
        let manifest =
            |id: &str| format!("{}provides = [\"lyrics\"]\n", MANIFEST.replace("ID", id));
        put(
            &dirs.bundled[0],
            "ours",
            &manifest("ours"),
            Some("plugin.wasm"),
        );
        put(
            &dirs.user,
            "theirs",
            &manifest("theirs"),
            Some("plugin.wasm"),
        );
        put(
            &dirs.user,
            "plain",
            &MANIFEST.replace("ID", "plain"),
            Some("plugin.wasm"),
        );

        // Where a plugin came from is told apart from what it says of
        // itself: only the first may be offered before it is switched on,
        // and that is for whoever reads the list to hold to.
        let found = scan(&dirs);
        let said: Vec<_> = found
            .iter()
            .map(|p| (p.id.as_str(), p.first_party, p.provides.join(",")))
            .collect();
        assert_eq!(
            said,
            [
                ("ours", true, "lyrics".to_owned()),
                ("plain", false, String::new()),
                ("theirs", false, "lyrics".to_owned()),
            ]
        );
    }

    #[test]
    fn says_why_a_plugin_cannot_be_run() {
        let scratch = Scratch::new();
        let dirs = scratch.dirs();
        let manifest = |id: &str| MANIFEST.replace("ID", id);
        put(
            &dirs.user,
            "misnamed",
            &manifest("other-name"),
            Some("plugin.wasm"),
        );
        put(&dirs.user, "no-file", &manifest("no-file"), None);
        put(&dirs.user, "broken", "id = ", Some("plugin.wasm"));
        put(
            &dirs.user,
            "service",
            &manifest("service").replace("background", "provider"),
            Some("plugin.wasm"),
        );
        put(
            &dirs.user,
            "escapes",
            &format!(
                "{}component = \"../no-file/plugin.wasm\"\n",
                manifest("escapes")
            ),
            Some("plugin.wasm"),
        );
        // A folder with no manifest is not a plugin at all.
        std::fs::create_dir_all(dirs.user.join("just-a-folder")).expect("made");

        let found = scan(&dirs);
        let why = |id: &str| {
            let plugin = found.iter().find(|p| p.id == id).expect("it is listed");
            plugin.component.clone().expect_err("it cannot be run")
        };
        assert_eq!(found.len(), 5);
        assert!(why("misnamed").contains("other-name"));
        assert!(why("no-file").contains("plugin.wasm is missing"));
        assert!(why("broken").contains("not valid"));
        assert!(why("service").contains("not supported yet"));
        assert!(why("escapes").contains("own folder"));
    }

    #[test]
    fn permission_keys_keep_their_order() {
        let plugin = Found {
            id: "p".into(),
            name: "P".into(),
            version: String::new(),
            description: String::new(),
            first_party: false,
            provides: Vec::new(),
            permissions: Permissions {
                network: vec!["b.example".into(), "a.example".into(), "B.example".into()],
                player: true,
                player_control: true,
                service_lyrics: true,
            },
            component: Err(String::new()),
        };
        assert_eq!(
            plugin.permission_keys(),
            [
                "player",
                "player_control",
                "service_lyrics",
                "network:b.example",
                "network:a.example"
            ]
        );
    }
}
