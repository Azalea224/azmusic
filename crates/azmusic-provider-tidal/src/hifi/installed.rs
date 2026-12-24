// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding TIDAL Hi-Fi on this computer, and starting it.
//!
//! azmusic does not ship it and does not download it, as with yt-dlp. It
//! starts the one it finds, the way the desktop's menu does: by its
//! menu entry, whose command has the switches its packager saw fit to
//! give it. One without an entry is started by its name.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use azmusic_provider::find_program;
use tokio::process::Command;

/// What its menu entry is called: in the packages of the distributions,
/// on Flathub, and as a snap.
const ENTRIES: [&str; 3] = [
    "tidal-hifi.desktop",
    "com.mastermindzh.tidal-hifi.desktop",
    "tidal-hifi_tidal-hifi.desktop",
];
/// What the program itself is called.
const PROGRAM: &str = "tidal-hifi";
/// The most that is read of a menu entry.
const LONGEST_ENTRY: u64 = 256 * 1024;

/// Where TIDAL Hi-Fi is looked for when it does not answer.
#[derive(Debug, Clone, Default)]
pub struct PlayerPlaces {
    /// The folders whose `applications` hold menu entries, the user's own
    /// first.
    data: Vec<PathBuf>,
    /// `PATH`.
    path: Option<OsString>,
}

impl PlayerPlaces {
    /// Where this desktop keeps its programs. The one place that reads
    /// the real environment: a test must not start the developer's.
    pub fn of_this_desktop() -> Self {
        let absolute = |dir: OsString| Some(PathBuf::from(dir)).filter(|dir| dir.is_absolute());
        let home = std::env::var_os("HOME").and_then(absolute);
        let own = std::env::var_os("XDG_DATA_HOME")
            .and_then(absolute)
            .or_else(|| home.map(|home| home.join(".local/share")));
        let system = std::env::var_os("XDG_DATA_DIRS")
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        // Not every session names Flatpak's.
        let flatpak = own.iter().map(|own| own.join("flatpak/exports/share"));
        let flatpak = flatpak.chain([PathBuf::from("/var/lib/flatpak/exports/share")]);
        Self {
            data: own
                .iter()
                .cloned()
                .chain(std::env::split_paths(&system))
                .chain(flatpak)
                .collect(),
            path: std::env::var_os("PATH"),
        }
    }

    /// Only these folders, for a test.
    #[cfg(test)]
    pub(crate) fn only(data: &Path, path: &Path) -> Self {
        Self {
            data: vec![data.to_owned()],
            path: Some(path.into()),
        }
    }

    /// The one that is installed, if any.
    pub(crate) fn find(&self) -> Option<Installed> {
        let entries = self
            .data
            .iter()
            .flat_map(|dir| ENTRIES.map(|name| dir.join("applications").join(name)));
        let by_entry = entries.filter_map(|location| {
            let command = command_of(&read(&location)?)?;
            Some(Installed { location, command })
        });
        let by_name = find_program(Path::new(PROGRAM), self.path.as_deref()).map(|location| {
            let command = vec![location.to_string_lossy().into_owned()];
            Installed { location, command }
        });
        // An entry outlives its program when the user made it.
        by_entry.chain(by_name).find(|found| {
            find_program(Path::new(&found.command[0]), self.path.as_deref()).is_some()
        })
    }
}

/// A TIDAL Hi-Fi that can be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    /// Its menu entry, or the program.
    pub(crate) location: PathBuf,
    /// What to start, and with which arguments. Never empty.
    command: Vec<String>,
}

impl Installed {
    /// Starts it and leaves it to itself: it is a program with a window of
    /// its own, which the user may go on using when azmusic has closed.
    pub(crate) fn start(&self) -> std::io::Result<()> {
        let mut command = Command::new(&self.command[0]);
        command
            .args(&self.command[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Not ended with azmusic by a Ctrl+C in its terminal.
            .process_group(0)
            .kill_on_drop(false);
        // Set when azmusic runs from its AppImage. A program that knows
        // them takes the AppImage they name for its own.
        for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            command.env_remove(name);
        }
        // Tokio waits for it once it has ended, so nothing is left of it.
        command.spawn().map(drop)
    }
}

/// The text of a menu entry, if there is one.
fn read(entry: &Path) -> Option<String> {
    let known = std::fs::metadata(entry).ok()?;
    if !known.is_file() || known.len() > LONGEST_ENTRY {
        return None;
    }
    std::fs::read_to_string(entry).ok()
}

/// The command a menu entry starts its program with. `None` for one that
/// starts none, or that the user has hidden.
fn command_of(entry: &str) -> Option<Vec<String>> {
    let mut command = None;
    // The groups after the first are further things to do with it.
    let group = entry
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    for (key, value) in group.filter_map(|line| line.split_once('=')) {
        match (key.trim_end(), value.trim_start()) {
            ("Hidden", "true") => return None,
            ("Exec", value) => command = words(value),
            _ => {}
        }
    }
    command
}

/// Splits a command as the Desktop Entry Specification has it: at spaces,
/// but for what is in double quotes, and without the codes that stand for
/// the files or addresses it is to open, since it is to open none.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut letters = command.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().push(letters.next()?),
            '%' if !quoted => {
                if letters.next()? == '%' {
                    word.get_or_insert_default().push('%');
                }
            }
            ' ' | '\t' if !quoted => words.extend(word.take()),
            other => word.get_or_insert_default().push(other),
        }
    }
    words.extend(word);
    (!quoted && !words.is_empty()).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the entry of the Arch package has it.
    const ENTRY: &str = "[Desktop Entry]\nName=TIDAL Hi-Fi\n\
        Exec=tidal-hifi --no-sandbox --enable-features=UseOzonePlatform %U\n\
        MimeType=x-scheme-handler/tidal;\n\
        [Desktop Action new]\nExec=something-else\n";

    #[test]
    fn a_menu_entry_says_how_to_start_it() {
        let of = |entry: &str| command_of(entry).unwrap_or_default();
        assert_eq!(
            of(ENTRY),
            [
                "tidal-hifi",
                "--no-sandbox",
                "--enable-features=UseOzonePlatform"
            ]
        );
        // Flatpak's, which marks where addresses would go.
        let flatpak = "[Desktop Entry]\nExec=/usr/bin/flatpak run --command=tidal-hifi \
            --file-forwarding com.mastermindzh.tidal-hifi @@u %U @@";
        assert_eq!(of(flatpak)[0], "/usr/bin/flatpak");
        assert_eq!(
            of(flatpak)[4..],
            ["com.mastermindzh.tidal-hifi", "@@u", "@@"]
        );
        // One the user wrote.
        let own = "[Desktop Entry]\nExec = \"/home/a b/tidal \\\"hifi\\\"\" --at=50%% \"\" %f\n";
        assert_eq!(of(own), ["/home/a b/tidal \"hifi\"", "--at=50%", ""]);
        for nothing in [
            "",
            "Exec=tidal-hifi",
            "[Desktop Entry]\nName=TIDAL Hi-Fi",
            "[Desktop Entry]\nExec=\"tidal-hifi",
            "[Desktop Entry]\nExec=%U",
            "[Desktop Entry]\nExec=tidal-hifi\nHidden=true",
        ] {
            assert_eq!(command_of(nothing), None, "{nothing:?}");
        }
    }
}
